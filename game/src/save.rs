//! Character persistence in SQLite (via the std-only lf-db FFI bridge).
//! One `SaveSystem` per world; characters are keyed by (world, name).
//!
//! Tables: characters, char_inv, char_eq, char_chest, char_quests.

use lf_db::{Db, Value};
use lf_rpg::{Item, ItemKind, Slot};
use crate::sim::Player;

// ---------------------------------------------------------------------------
// Serializable item / character records
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, Default)]
pub struct ItemSave {
    pub key: String,
    pub name: String,
    pub kind: u8,
    pub slot: Option<u8>,
    pub rarity: u32,
    pub count: u32,
    pub atk: u32,
    pub def: u32,
    pub hp: u32,
    pub mp: u32,
    pub spd: u32,
    pub crit: u32,
    pub dodge: u32,
    pub heal: u32,
    pub mana: u32,
    pub enchant: i32,
    pub val: u32,
}

impl ItemSave {
    pub fn from_item(it: &Item) -> Self {
        ItemSave {
            key: it.key.clone(),
            name: it.name.clone(),
            kind: it.kind as u8,
            slot: it.slot.map(|s| s as u8),
            rarity: it.rarity,
            count: it.count,
            atk: it.atk.round() as u32,
            def: it.def.round() as u32,
            hp: it.hp.round() as u32,
            mp: it.mp.round() as u32,
            spd: it.spd.round() as u32,
            crit: it.crit.round() as u32,
            dodge: it.dodge.round() as u32,
            heal: it.heal.round() as u32,
            mana: it.mana.round() as u32,
            enchant: it.enchant as i32,
            val: it.val,
        }
    }
}

pub fn save_to_item(s: ItemSave) -> Item {
    let kind = match s.kind {
        1 => ItemKind::Armor,
        2 => ItemKind::Trinket,
        3 => ItemKind::Potion,
        4 => ItemKind::Material,
        _ => ItemKind::Weapon,
    };
    let slot = s.slot.map(|v| match v {
        1 => Slot::Armor,
        2 => Slot::Trinket,
        _ => Slot::Weapon,
    });
    Item {
        key: s.key,
        name: s.name,
        kind,
        slot,
        rarity: s.rarity,
        count: s.count,
        atk: s.atk as f32,
        def: s.def as f32,
        hp: s.hp as f32,
        mp: s.mp as f32,
        spd: s.spd as f32,
        crit: s.crit as f32,
        dodge: s.dodge as f32,
        heal: s.heal as f32,
        mana: s.mana as f32,
        enchant: s.enchant as u32,
        val: s.val,
    }
}

pub fn saves_to_items(v: &[ItemSave]) -> Vec<Item> {
    v.iter().map(|s| save_to_item(s.clone())).collect()
}

#[derive(Clone, Debug)]
pub struct CharSave {
    pub world: String,
    pub owner: String,
    pub name: String,
    pub cls: u32,
    pub level: u32,
    pub xp: u32,
    pub gold: u32,
    pub tier: u32,
    pub gm: bool,
    pub respawn: [f32; 3],
    pub inv: Vec<ItemSave>,
    pub eq: Vec<Option<ItemSave>>,
    pub chest: Vec<ItemSave>,
    /// (quest key, status, progress count)
    pub quests: Vec<(String, u8, u32)>,
    pub last_seen: i64,
}

impl Default for CharSave {
    fn default() -> Self {
        CharSave {
            world: String::new(),
            owner: String::new(),
            name: String::new(),
            cls: 0,
            level: 1,
            xp: 0,
            gold: 0,
            tier: 0,
            gm: false,
            respawn: [1.0, 0.0, 0.0],
            inv: Vec::new(),
            eq: Vec::new(),
            chest: Vec::new(),
            quests: Vec::new(),
            last_seen: 0,
        }
    }
}

pub fn player_to_save(p: &Player) -> CharSave {
    CharSave {
        world: String::new(), // filled in by the SaveSystem
        owner: String::new(), // resolved at save time (account claim)
        name: p.name.clone(),
        cls: p.cls,
        level: p.level,
        xp: p.xp,
        gold: p.gold,
        tier: p.tier,
        gm: p.gm,
        respawn: [p.respawn.0 as f32, p.respawn.1, p.respawn.2],
        inv: p.inv.iter().map(ItemSave::from_item).collect(),
        eq: p.eq.iter().map(|i| i.as_ref().map(ItemSave::from_item)).collect(),
        chest: p.chest.iter().map(ItemSave::from_item).collect(),
        quests: p
            .quests
            .iter()
            .map(|(k, s)| (k.clone(), s.status, s.count))
            .collect(),
        last_seen: now(),
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// SaveSystem
// ---------------------------------------------------------------------------
const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS characters(
        world TEXT NOT NULL, name TEXT NOT NULL,
        cls INTEGER, level INTEGER, xp INTEGER, gold INTEGER, tier INTEGER, gm INTEGER,
        rz REAL, rx REAL, ry REAL, last_seen INTEGER,
        owner TEXT DEFAULT '',
        PRIMARY KEY(world, name))",
    "CREATE TABLE IF NOT EXISTS accounts(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        salt TEXT NOT NULL, hash TEXT NOT NULL,
        created INTEGER)",
    "CREATE TABLE IF NOT EXISTS char_inv(
        world TEXT, name TEXT, idx INTEGER, key TEXT, iname TEXT,
        kind INTEGER, slot INTEGER, rarity INTEGER, count INTEGER,
        atk INTEGER, def INTEGER, hp INTEGER, mp INTEGER,
        spd INTEGER, crit INTEGER, dodge INTEGER, heal INTEGER, mana INTEGER,
        enchant INTEGER, val INTEGER,
        PRIMARY KEY(world, name, idx))",
    "CREATE TABLE IF NOT EXISTS char_eq(
        world TEXT, name TEXT, slot INTEGER, key TEXT, iname TEXT,
        kind INTEGER, slot2 INTEGER, rarity INTEGER, count INTEGER,
        atk INTEGER, def INTEGER, hp INTEGER, mp INTEGER,
        spd INTEGER, crit INTEGER, dodge INTEGER, heal INTEGER, mana INTEGER,
        enchant INTEGER, val INTEGER,
        PRIMARY KEY(world, name, slot))",
    "CREATE TABLE IF NOT EXISTS char_chest(
        world TEXT, name TEXT, idx INTEGER, key TEXT, iname TEXT,
        kind INTEGER, slot INTEGER, rarity INTEGER, count INTEGER,
        atk INTEGER, def INTEGER, hp INTEGER, mp INTEGER,
        spd INTEGER, crit INTEGER, dodge INTEGER, heal INTEGER, mana INTEGER,
        enchant INTEGER, val INTEGER,
        PRIMARY KEY(world, name, idx))",
    "CREATE TABLE IF NOT EXISTS char_quests(
        world TEXT, name TEXT, key TEXT, status INTEGER, count INTEGER,
        PRIMARY KEY(world, name, key))",
    "CREATE TABLE IF NOT EXISTS friends(
        owner TEXT NOT NULL, name TEXT NOT NULL COLLATE NOCASE,
        created INTEGER,
        PRIMARY KEY(owner, name))",
    "CREATE TABLE IF NOT EXISTS blocks(
        owner TEXT NOT NULL, name TEXT NOT NULL COLLATE NOCASE,
        created INTEGER,
        PRIMARY KEY(owner, name))",
    "CREATE TABLE IF NOT EXISTS pms(
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        to_acc TEXT NOT NULL COLLATE NOCASE, from_acc TEXT NOT NULL,
        from_name TEXT NOT NULL, body TEXT NOT NULL, ts INTEGER,
        read INTEGER DEFAULT 0)",
];

/// Escape a string for embedding into a SQL literal (query() has no params).
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// One account row: username, salt bytes and the salted password hash.
#[derive(Clone, Debug)]
pub struct AccountRec {
    pub name: String,
    pub salt: Vec<u8>,
    pub hash: String,
}

/// Salted password hash — FNV-1a over salt||password, then 1000 mixing
/// rounds. Deterministic, std-only, no table constants: plenty for a local
/// game server's account gate (the salt keeps identical passwords from
/// hashing alike, and plaintext never touches the database).
pub fn hash_password(salt: &[u8], pass: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in salt.iter().chain(pass.iter()) {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0143);
    }
    for i in 1..=1000u64 {
        h = (h ^ i).wrapping_mul(0x0000_0100_0143);
        h ^= h >> 33;
        h = h.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 27;
    }
    format!("{:016x}", h)
}

fn hex_encode(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

fn hex_decode(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect()
}

pub struct SaveSystem {
    db: Db,
    pub world: String,
}

impl SaveSystem {
    /// (dll path, sqlite version) when a working SQLite is found
    pub fn available() -> Option<(String, String)> {
        lf_db::available()
    }

    pub fn open(world: &str, path: &str) -> Result<Self, String> {
        let db = Db::open(path)?;
        for stmt in SCHEMA {
            db.execute(stmt)?;
        }
        // legacy DBs predate the account system: characters had no owner
        // column — add it (existing rows become '').
        let cols = db.query("PRAGMA table_info('characters')")?;
        if !cols.iter().any(|r| r.get(1).as_str() == "owner") {
            db.execute("ALTER TABLE characters ADD COLUMN owner TEXT DEFAULT ''")?;
        }
        Ok(SaveSystem { db, world: world.to_string() })
    }

    pub fn version(&self) -> String {
        self.db.version()
    }

    /// persist a character (upsert + full replacement of inventory/quests)
    pub fn save(&self, cs: &CharSave) -> Result<(), String> {
        let w = &self.world;
        let n = &cs.name;
        let db = &self.db;
        // Owner resolution: an explicit CharSave.owner wins; otherwise keep
        // whatever the row already had (the DELETE+INSERT cycle would drop it).
        let owner = if !cs.owner.is_empty() {
            cs.owner.clone()
        } else {
            self.owner_of(n).unwrap_or_default()
        };

        db.exec(
            "DELETE FROM characters WHERE world=? AND name=?",
            &[Value::Text(w.clone()), Value::Text(n.clone())],
        )?;
        db.exec(
            "INSERT INTO characters(world,name,cls,level,xp,gold,tier,gm,rz,rx,ry,last_seen,owner) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
            &[
                Value::Text(w.clone()),
                Value::Text(n.clone()),
                Value::Int(cs.cls as i64),
                Value::Int(cs.level as i64),
                Value::Int(cs.xp as i64),
                Value::Int(cs.gold as i64),
                Value::Int(cs.tier as i64),
                Value::Int(cs.gm as i64),
                Value::Real(cs.respawn[0] as f64),
                Value::Real(cs.respawn[1] as f64),
                Value::Real(cs.respawn[2] as f64),
                Value::Int(cs.last_seen),
                Value::Text(owner),
            ],
        )?;

        let tables: Vec<(&str, &str, Box<dyn Iterator<Item = (i64, &ItemSave)>>)> = vec![
            // (table, key column: char_inv/char_chest use `idx`, char_eq uses `slot`
            //  as its position PK and stores the item's slot in `slot2`)
            ("char_inv", "idx", Box::new(cs.inv.iter().enumerate().map(|(i, it)| (i as i64, it)))),
            ("char_chest", "idx", Box::new(cs.chest.iter().enumerate().map(|(i, it)| (i as i64, it)))),
            ("char_eq", "slot", Box::new(cs.eq.iter().enumerate().filter_map(|(i, it)| it.as_ref().map(|it| (i as i64, it))))),
        ];
        for (table, keycol, rows) in tables {
            db.exec(
                &format!("DELETE FROM {} WHERE world=? AND name=?", table),
                &[Value::Text(w.clone()), Value::Text(n.clone())],
            )?;
            for (idx, it) in rows {
                insert_item_row(db, table, keycol, w, n, idx, it)?;
            }
        }

        db.exec(
            "DELETE FROM char_quests WHERE world=? AND name=?",
            &[Value::Text(w.clone()), Value::Text(n.clone())],
        )?;
        for (k, s, c) in &cs.quests {
            db.exec(
                "INSERT INTO char_quests(world,name,key,status,count) VALUES(?,?,?,?,?)",
                &[
                    Value::Text(w.clone()),
                    Value::Text(n.clone()),
                    Value::Text(k.clone()),
                    Value::Int(*s as i64),
                    Value::Int(*c as i64),
                ],
            )?;
        }
        Ok(())
    }

    /// load a character (None = never played on this world)
    pub fn load(&self, name: &str) -> Result<Option<CharSave>, String> {
        let w = &self.world;
        let db = &self.db;
        let row = db.exec(
            "SELECT cls,level,xp,gold,tier,gm,rz,rx,ry,last_seen,owner FROM characters WHERE world=? AND name=?",
            &[Value::Text(w.clone()), Value::Text(name.to_string())],
        )?;
        let Some(r) = row else { return Ok(None) };
        let mut cs = CharSave {
            world: w.clone(),
            name: name.to_string(),
            cls: r.get(0).as_i64() as u32,
            level: r.get(1).as_i64().max(1) as u32,
            xp: r.get(2).as_i64() as u32,
            gold: r.get(3).as_i64() as u32,
            tier: r.get(4).as_i64() as u32,
            gm: r.get(5).as_i64() != 0,
            respawn: [r.get(6).as_f64() as f32, r.get(7).as_f64() as f32, r.get(8).as_f64() as f32],
            inv: Vec::new(),
            eq: Vec::new(),
            chest: Vec::new(),
            quests: Vec::new(),
            last_seen: r.get(9).as_i64(),
            owner: r.get(10).as_str(),
        };

        let sql = &format!(
            "SELECT key,iname,kind,slot,rarity,count,atk,def,hp,mp,spd,crit,dodge,heal,mana,enchant,val FROM char_inv WHERE world={} AND name={} ORDER BY idx",
            q(w), q(name)
        );
        for r in db.query(sql)? {
            cs.inv.push(item_from_row(&r));
        }
        let sql = &format!(
            "SELECT key,iname,kind,slot2,rarity,count,atk,def,hp,mp,spd,crit,dodge,heal,mana,enchant,val FROM char_eq WHERE world={} AND name={} ORDER BY slot",
            q(w), q(name)
        );
        for r in db.query(sql)? {
            cs.eq.push(Some(item_from_row(&r)));
        }
        let sql = &format!(
            "SELECT key,iname,kind,slot,rarity,count,atk,def,hp,mp,spd,crit,dodge,heal,mana,enchant,val FROM char_chest WHERE world={} AND name={} ORDER BY idx",
            q(w), q(name)
        );
        for r in db.query(sql)? {
            cs.chest.push(item_from_row(&r));
        }
        let sql = &format!(
            "SELECT key,status,count FROM char_quests WHERE world={} AND name={}",
            q(w), q(name)
        );
        for r in db.query(sql)? {
            cs.quests.push((r.get(0).as_str(), r.get(1).as_i64() as u8, r.get(2).as_i64() as u32));
        }
        Ok(Some(cs))
    }

    /// (name, class, level, last_seen) for the character select screen
    pub fn list(&self) -> Result<Vec<(String, u32, u32, i64)>, String> {
        let sql = format!(
            "SELECT name,cls,level,last_seen FROM characters WHERE world={} ORDER BY name",
            q(&self.world)
        );
        let mut out = Vec::new();
        for r in self.db.query(&sql)? {
            out.push((r.get(0).as_str(), r.get(1).as_i64() as u32, r.get(2).as_i64() as u32, r.get(3).as_i64()));
        }
        Ok(out)
    }

    /// (name, class, level, last_seen) for characters owned by an account —
    /// the selection screen behind the login/registration gate lists only these.
    pub fn list_for_owner(&self, owner: &str) -> Result<Vec<(String, u32, u32, i64)>, String> {
        let sql = format!(
            "SELECT name,cls,level,last_seen FROM characters WHERE world={} AND owner={} ORDER BY name",
            q(&self.world), q(owner)
        );
        let mut out = Vec::new();
        for r in self.db.query(&sql)? {
            out.push((r.get(0).as_str(), r.get(1).as_i64() as u32, r.get(2).as_i64() as u32, r.get(3).as_i64()));
        }
        Ok(out)
    }

    /// Attribute a character to an account ("" = unowned legacy character).
    pub fn set_owner(&self, name: &str, owner: &str) {
        let _ = self.db.exec(
            "UPDATE characters SET owner=? WHERE world=? AND name=?",
            &[Value::Text(owner.to_string()), Value::Text(self.world.clone()), Value::Text(name.to_string())],
        );
    }

    /// The account owning a saved character (None = never played; "" = unowned).
    pub fn owner_of(&self, name: &str) -> Option<String> {
        let r = self.db.exec(
            "SELECT owner FROM characters WHERE world=? AND name=?",
            &[Value::Text(self.world.clone()), Value::Text(name.to_string())],
        )
        .ok()??;
        Some(r.get(0).as_str())
    }

    // ----- friends / blocks / private messages ------------------------------

    /// friend/block names for an account (empty = no list yet)
    pub fn list_friends(&self, owner: &str) -> Vec<String> {
        social_list(&self.db, "friends", owner)
    }

    pub fn list_blocks(&self, owner: &str) -> Vec<String> {
        social_list(&self.db, "blocks", owner)
    }

    pub fn add_friend(&self, owner: &str, name: &str) {
        social_insert(&self.db, "friends", owner, name);
    }

    pub fn remove_friend(&self, owner: &str, name: &str) {
        social_delete(&self.db, "friends", owner, name);
    }

    pub fn add_block(&self, owner: &str, name: &str) {
        social_insert(&self.db, "blocks", owner, name);
    }

    pub fn remove_block(&self, owner: &str, name: &str) {
        social_delete(&self.db, "blocks", owner, name);
    }

    /// store a private message — delivered to the receiver on their next login
    pub fn add_pm(&self, to: &str, from_acc: &str, from_name: &str, body: &str) {
        let ok = self.db.exec(
            "INSERT INTO pms(to_acc,from_acc,from_name,body,ts,read) VALUES(?,?,?,?,?,0)",
            &[
                Value::Text(to.to_string()),
                Value::Text(from_acc.to_string()),
                Value::Text(from_name.to_string()),
                Value::Text(body.to_string()),
                Value::Int(now()),
            ],
        ).is_ok();
        if !ok {
            return;
        }
        // keep the newest 200 per receiver
        let sql = format!("SELECT COUNT(*) FROM pms WHERE to_acc={}", q(to));
        if let Ok(rows) = self.db.query(&sql) {
            let n = rows.iter().next().map(|r| r.get(0).as_i64()).unwrap_or(0);
            if n > 200 {
                let _ = self.db.exec(
                    "DELETE FROM pms WHERE to_acc=? AND id NOT IN (SELECT id FROM pms WHERE to_acc=? ORDER BY id DESC LIMIT 200)",
                    &[Value::Text(to.to_string()), Value::Text(to.to_string())],
                );
            }
        }
    }

    /// unread PMs for a receiver: (from_acc, from_name, body), oldest first
    pub fn unread_pms(&self, to: &str) -> Vec<(String, String, String)> {
        let sql = format!(
            "SELECT from_acc,from_name,body FROM pms WHERE to_acc={} AND read=0 ORDER BY id",
            q(to)
        );
        let mut out = Vec::new();
        if let Ok(rows) = self.db.query(&sql) {
            for r in rows {
                out.push((r.get(0).as_str(), r.get(1).as_str(), r.get(2).as_str()));
            }
        }
        out
    }

    /// mark all of a receiver's PMs as read (call after delivering them)
    pub fn mark_pms_read(&self, to: &str) {
        let _ = self.db.exec(
            "UPDATE pms SET read=1 WHERE to_acc=? AND read=0",
            &[Value::Text(to.to_string())],
        );
    }

    // ----- accounts ----------------------------------------------------------

    /// Look up an account by username (the UNIQUE COLLATE NOCASE constraint
    /// makes the lookup case-insensitive; the stored spelling is returned).
    pub fn find_account(&self, name: &str) -> Option<AccountRec> {
        let rows = self
            .db
            .query_exec(
                "SELECT name,salt,hash FROM accounts WHERE name=?",
                &[Value::Text(name.to_string())],
            )
            .ok()?;
        let r = rows.into_iter().next()?;
        Some(AccountRec {
            name: r.get(0).as_str(),
            salt: hex_decode(&r.get(1).as_str()),
            hash: r.get(2).as_str(),
        })
    }

    /// Create an account: 16 salt bytes + the salted password hash. None =
    /// the name is taken or the insert failed.
    pub fn create_account(&self, name: &str, pass: &[u8]) -> Option<AccountRec> {
        // xorshift seeded from the clock: salt randomness without a rand crate
        let mut x = (now() as u64) ^ ((name.len() as u64) << 16) ^ ((pass.len() as u64) << 3) ^ 0x9e37_79b9;
        x |= 1;
        let mut salt = vec![0u8; 16];
        for b in salt.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = (x & 0xff) as u8;
        }
        let salt_hex = hex_encode(&salt);
        let hash = hash_password(&salt, pass);
        if self.db.exec(
            "INSERT INTO accounts(name,salt,hash,created) VALUES(?,?,?,?)",
            &[
                Value::Text(name.to_string()),
                Value::Text(salt_hex),
                Value::Text(hash.clone()),
                Value::Int(now()),
            ],
        ).is_err() {
            return None;
        }
        Some(AccountRec { name: name.to_string(), salt, hash })
    }

    pub fn delete(&self, name: &str) -> Result<(), String> {
        let w = &self.world;
        let db = &self.db;
        for t in ["characters", "char_inv", "char_eq", "char_chest", "char_quests"] {
            db.exec(
                &format!("DELETE FROM {} WHERE world=? AND name=?", t),
                &[Value::Text(w.clone()), Value::Text(name.to_string())],
            )?;
        }
        Ok(())
    }
}

fn insert_item_row(db: &Db, table: &str, keycol: &str, w: &str, n: &str, idx: i64, it: &ItemSave) -> Result<(), String> {
    // keycol: position column (`idx` for inv/chest, `slot` for eq)
    // the item's own slot goes to `slot` (inv/chest) or `slot2` (eq)
    let slotcol = if keycol == "slot" { "slot2" } else { "slot" };
    db.exec(
        &format!(
            "INSERT INTO {}(world,name,{kc},key,iname,kind,{sc},rarity,count,atk,def,hp,mp,spd,crit,dodge,heal,mana,enchant,val) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            table, kc = keycol, sc = slotcol
        ),
        &[
            Value::Text(w.to_string()),
            Value::Text(n.to_string()),
            Value::Int(idx),
            Value::Text(it.key.clone()),
            Value::Text(it.name.clone()),
            Value::Int(it.kind as i64),
            Value::Int(match it.slot { Some(s) => s as i64, None => -1 }),
            Value::Int(it.rarity as i64),
            Value::Int(it.count as i64),
            Value::Int(it.atk as i64),
            Value::Int(it.def as i64),
            Value::Int(it.hp as i64),
            Value::Int(it.mp as i64),
            Value::Int(it.spd as i64),
            Value::Int(it.crit as i64),
            Value::Int(it.dodge as i64),
            Value::Int(it.heal as i64),
            Value::Int(it.mana as i64),
            Value::Int(it.enchant as i64),
            Value::Int(it.val as i64),
        ],
    )?;
    Ok(())
}

fn item_from_row(r: &lf_db::Row) -> ItemSave {
    ItemSave {
        key: r.get(0).as_str(),
        name: r.get(1).as_str(),
        kind: r.get(2).as_i64() as u8,
        slot: if r.get(3).is_null() || r.get(3).as_i64() < 0 { None } else { Some(r.get(3).as_i64() as u8) },
        rarity: r.get(4).as_i64() as u32,
        count: r.get(5).as_i64().max(1) as u32,
        atk: r.get(6).as_i64() as u32,
        def: r.get(7).as_i64() as u32,
        hp: r.get(8).as_i64() as u32,
        mp: r.get(9).as_i64() as u32,
        spd: r.get(10).as_i64() as u32,
        crit: r.get(11).as_i64() as u32,
        dodge: r.get(12).as_i64() as u32,
        heal: r.get(13).as_i64() as u32,
        mana: r.get(14).as_i64() as u32,
        enchant: r.get(15).as_i64() as i32,
        val: r.get(16).as_i64() as u32,
    }
}

fn social_list(db: &Db, table: &str, owner: &str) -> Vec<String> {
    let sql = format!(
        "SELECT name FROM {} WHERE owner={} ORDER BY name COLLATE NOCASE",
        table, q(owner)
    );
    let mut out = Vec::new();
    if let Ok(rows) = db.query(&sql) {
        for r in rows {
            out.push(r.get(0).as_str());
        }
    }
    out
}

fn social_insert(db: &Db, table: &str, owner: &str, name: &str) {
    let _ = db.exec(
        &format!("INSERT OR IGNORE INTO {}(owner,name,created) VALUES(?,?,?)", table),
        &[Value::Text(owner.to_string()), Value::Text(name.to_string()), Value::Int(now())],
    );
}

fn social_delete(db: &Db, table: &str, owner: &str, name: &str) {
    // `name` is COLLATE NOCASE, so this also matches the other spelling case
    let _ = db.exec(
        &format!("DELETE FROM {} WHERE owner=? AND name=?", table),
        &[Value::Text(owner.to_string()), Value::Text(name.to_string())],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_deterministic_and_salted() {
        let salt = [1u8, 2, 3, 4];
        let h1 = hash_password(&salt, b"hashdoge");
        let h2 = hash_password(&salt, b"hashdoge");
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 16);
        // different salt -> different hash
        assert_ne!(hash_password(&[9u8; 16], b"hashdoge"), h1);
    }

    #[test]
    fn accounts_and_owner_round_trip() {
        let path = std::env::temp_dir().join("lf-save-accounts-test.sqlite");
        let _ = std::fs::remove_file(&path);
        let p = path.to_string_lossy().into_owned();
        let s = SaveSystem::open("w", &p).unwrap();
        // account: create + case-insensitive lookup + wrong password
        let acc = s.create_account("Hero", b"s3cret!").unwrap();
        let found = s.find_account("hero").unwrap();
        assert_eq!(found.hash, acc.hash);
        assert_eq!(found.salt, acc.salt);
        assert_ne!(hash_password(&found.salt, b"wrong"), found.hash);
        assert!(s.find_account("hero").is_some());
        // owner: two characters, one claimed, one legacy-unowned
        let alpha = CharSave { name: "alpha".into(), owner: "hero".into(), ..Default::default() };
        s.save(&alpha).unwrap();
        let beta = CharSave { name: "beta".into(), owner: String::new(), ..Default::default() };
        s.save(&beta).unwrap();
        assert_eq!(s.owner_of("alpha").unwrap(), "hero");
        assert_eq!(s.owner_of("beta").unwrap(), "");
        // claim sticks through a later save (owner kept across the rewrite)
        s.set_owner("beta", "hero");
        assert_eq!(s.owner_of("beta").unwrap(), "hero");
        let mut bare = CharSave { name: "gamma".into(), owner: String::new(), ..Default::default() };
        s.save(&bare).unwrap();
        s.set_owner("gamma", "hero");
        bare.level = 2;
        s.save(&bare).unwrap(); // resolves the row's owner, keeps 'hero'
        assert_eq!(s.owner_of("gamma").unwrap(), "hero");
        // per-account list vs legacy every-character list
        let names: Vec<String> = s.list_for_owner("hero").unwrap().into_iter().map(|(n, _, _, _)| n).collect();
        assert_eq!(names, vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()]);
        assert_eq!(s.list().unwrap().len(), 3);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn friends_blocks_pms_round_trip() {
        let path = std::env::temp_dir().join("lf-save-social-test.sqlite");
        let _ = std::fs::remove_file(&path);
        let p = path.to_string_lossy().into_owned();
        let s = SaveSystem::open("w", &p).unwrap();
        // friends: add (dedup + NOCASE), list, remove
        s.add_friend("hero", "Bob");
        s.add_friend("hero", "bob");
        assert_eq!(s.list_friends("hero"), vec!["Bob".to_string()]);
        s.add_friend("hero", "Cat");
        assert_eq!(s.list_friends("hero"), vec!["Bob".to_string(), "Cat".to_string()]);
        s.remove_friend("hero", "bob"); // NOCASE match on the stored spelling
        assert_eq!(s.list_friends("hero"), vec!["Cat".to_string()]);
        // blocks: an independent list — blocking does not un-friend
        s.add_block("hero", "Cat");
        assert_eq!(s.list_blocks("hero"), vec!["Cat".to_string()]);
        assert_eq!(s.list_friends("hero"), vec!["Cat".to_string()]);
        s.remove_block("hero", "CAT");
        assert!(s.list_blocks("hero").is_empty());
        // PMs: store, unread, mark read
        assert!(s.unread_pms("bob").is_empty());
        s.add_pm("bob", "hero", "Hero", "hey");
        s.add_pm("bob", "hero", "Hero", "hey again");
        let pms = s.unread_pms("bob");
        assert_eq!(pms.len(), 2);
        assert_eq!(pms[0], ("hero".to_string(), "Hero".to_string(), "hey".to_string()));
        s.mark_pms_read("bob");
        assert!(s.unread_pms("bob").is_empty());
        let _ = std::fs::remove_file(&path);
    }
}
