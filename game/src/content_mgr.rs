//! Content manager — quests live in SQLite so they are easy to ADD, MANAGE
//! and DELETE without recompiling.
//!
//! Two tables:
//!   quest_def — DB-added or overridden quest definitions (keyed by key).
//!   quest_ban — keys deleted from the game (covers built-ins + generated).
//!
//! `apply_to_sim` rebuilds `sim.quests`: start from the code bank
//! (built-ins + seed-generated), drop banned keys, then overlay/add every
//! quest_def row. Call it after any change.

use lf_db::{Db, Value};
use lf_rpg::{QuestDef, QUESTS};
use crate::sim::WorldSim;
use crate::sim_quest::{Quest, quest_bank};

#[derive(Clone, Debug)]
pub struct DbQuest {
    pub key: String,
    pub name: String,
    pub desc: String,
    pub giver: String,
    /// 0 kill, 1 reach, 2 boss, 3 talk
    pub ty: u8,
    pub target: String,
    pub count: u32,
    pub xp: u32,
    pub gold: u32,
    pub item: Option<String>,
    pub next: Option<String>,
    pub repeatable: bool,
    pub min_level: u32,
}

impl DbQuest {
    pub fn from_def(d: &QuestDef) -> Self {
        DbQuest {
            key: d.key.to_string(),
            name: d.name.to_string(),
            desc: d.desc.to_string(),
            giver: d.giver.to_string(),
            ty: quest_ty_to_u8(d.ty),
            target: d.target.to_string(),
            count: d.count,
            xp: d.xp,
            gold: d.gold,
            item: d.item.map(|s| s.to_string()),
            next: d.next.map(|s| s.to_string()),
            repeatable: d.repeatable,
            min_level: 1,
        }
    }
    pub fn to_sim_quest(&self) -> Quest {
        let min_level = match self.key.as_str() {
            "q_welcome" | "q_hunt" => 1,
            "q_goblins" => 2,
            "q_wolves" => 3,
            "q_dungeon" => 6,
            "q_desert" => 8,
            "q_boss" => 10,
            "q_worldboss" => 40,
            _ => self.min_level,
        };
        Quest {
            key: self.key.clone(),
            name: self.name.clone(),
            desc: self.desc.clone(),
            giver: self.giver.clone(),
            ty: u8_to_quest_ty(self.ty),
            target: self.target.clone(),
            count: self.count,
            xp: self.xp,
            gold: self.gold,
            item: self.item.clone(),
            next: self.next.clone(),
            repeatable: self.repeatable,
            min_level,
            generated: false,
        }
    }
}

fn quest_ty_to_u8(ty: lf_rpg::QuestTy) -> u8 {
    match ty {
        lf_rpg::QuestTy::Kill => 0,
        lf_rpg::QuestTy::Reach => 1,
        lf_rpg::QuestTy::Boss => 2,
        lf_rpg::QuestTy::Talk => 3,
    }
}

fn u8_to_quest_ty(v: u8) -> lf_rpg::QuestTy {
    match v {
        1 => lf_rpg::QuestTy::Reach,
        2 => lf_rpg::QuestTy::Boss,
        3 => lf_rpg::QuestTy::Talk,
        _ => lf_rpg::QuestTy::Kill,
    }
}

const SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS quest_def(
        key TEXT PRIMARY KEY, name TEXT, desc TEXT, giver TEXT, ty INTEGER,
        target TEXT, count INTEGER, xp INTEGER, gold INTEGER,
        item TEXT, next TEXT, repeatable INTEGER, min_level INTEGER)",
    "CREATE TABLE IF NOT EXISTS quest_ban(key TEXT PRIMARY KEY)",
];

pub struct ContentStore {
    db: Db,
}

impl ContentStore {
    pub fn open(path: &str) -> Result<Self, String> {
        let db = Db::open(path)?;
        for s in SCHEMA {
            db.execute(s)?;
        }
        Ok(ContentStore { db })
    }

    /// first-boot seed: copy the built-in quest defs into the DB
    /// (so they can later be edited/deleted like any other quest).
    /// Returns the number of rows present after seeding.
    pub fn seed_defaults(&self) -> Result<u32, String> {
        for q in QUESTS {
            let d = DbQuest::from_def(q);
            self.db.exec(
                "INSERT OR IGNORE INTO quest_def(key,name,desc,giver,ty,target,count,xp,gold,item,next,repeatable,min_level) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &quest_params(&d),
            )?;
        }
        let rows = self.db.query("SELECT COUNT(*) FROM quest_def")?;
        Ok(rows.first().map(|r| r.get(0).as_i64() as u32).unwrap_or(0))
    }

    pub fn list_quests(&self) -> Result<Vec<DbQuest>, String> {
        let mut out = Vec::new();
        for r in self.db.query(
            "SELECT key,name,desc,giver,ty,target,count,xp,gold,item,next,repeatable,min_level FROM quest_def ORDER BY min_level, key",
        )? {
            out.push(DbQuest {
                key: r.get(0).as_str(),
                name: r.get(1).as_str(),
                desc: r.get(2).as_str(),
                giver: r.get(3).as_str(),
                ty: r.get(4).as_i64() as u8,
                target: r.get(5).as_str(),
                count: r.get(6).as_i64().max(1) as u32,
                xp: r.get(7).as_i64() as u32,
                gold: r.get(8).as_i64() as u32,
                item: if r.get(9).is_null() { None } else { Some(r.get(9).as_str()) },
                next: if r.get(10).is_null() { None } else { Some(r.get(10).as_str()) },
                repeatable: r.get(11).as_i64() != 0,
                min_level: r.get(12).as_i64().max(1) as u32,
            });
        }
        Ok(out)
    }

    pub fn list_banned(&self) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for r in self.db.query("SELECT key FROM quest_ban ORDER BY key")? {
            out.push(r.get(0).as_str());
        }
        Ok(out)
    }

    /// add or update a quest definition
    pub fn upsert_quest(&self, q: &DbQuest) -> Result<(), String> {
        self.db.exec(
            "INSERT INTO quest_def(key,name,desc,giver,ty,target,count,xp,gold,item,next,repeatable,min_level) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(key) DO UPDATE SET
               name=excluded.name, desc=excluded.desc, giver=excluded.giver, ty=excluded.ty,
               target=excluded.target, count=excluded.count, xp=excluded.xp, gold=excluded.gold,
               item=excluded.item, next=excluded.next, repeatable=excluded.repeatable, min_level=excluded.min_level",
            &quest_params(q),
        )?;
        self.db.exec(
            "DELETE FROM quest_ban WHERE key=?",
            &[Value::Text(q.key.clone())],
        )?;
        Ok(())
    }

    /// delete a quest — removes DB rows AND bans the key so generated/
    /// built-in content with the same key is also removed from the bank
    pub fn delete_quest(&self, key: &str) -> Result<(), String> {
        self.db.exec(
            "DELETE FROM quest_def WHERE key=?",
            &[Value::Text(key.to_string())],
        )?;
        self.db.exec(
            "INSERT OR IGNORE INTO quest_ban(key) VALUES(?)",
            &[Value::Text(key.to_string())],
        )?;
        Ok(())
    }

    /// un-delete (restores generated/built-in content; DB row stays deleted)
    pub fn restore_quest(&self, key: &str) -> Result<(), String> {
        self.db.exec(
            "DELETE FROM quest_ban WHERE key=?",
            &[Value::Text(key.to_string())],
        )?;
        Ok(())
    }

    /// rebuild `sim.quests` from code bank + DB.
    /// Returns (db quests applied, keys removed by ban).
    pub fn apply_to_sim(&self, sim: &mut WorldSim) -> Result<(u32, u32), String> {
        let banned = self.list_banned()?;
        let defs = self.list_quests()?;
        let mut bank = quest_bank(sim.seed);
        let mut removed = 0u32;
        for k in &banned {
            if let Some(pos) = bank.iter().position(|q| &q.key == k) {
                bank.swap_remove(pos);
                removed += 1;
            }
        }
        let mut applied = 0u32;
        for d in &defs {
            if let Some(pos) = bank.iter().position(|q| q.key == d.key) {
                bank[pos] = d.to_sim_quest();
            } else {
                bank.push(d.to_sim_quest());
            }
            applied += 1;
        }
        sim.quests = bank;
        Ok((applied, removed))
    }
}

fn quest_params(q: &DbQuest) -> Vec<Value> {
    vec![
        Value::Text(q.key.clone()),
        Value::Text(q.name.clone()),
        Value::Text(q.desc.clone()),
        Value::Text(q.giver.clone()),
        Value::Int(q.ty as i64),
        Value::Text(q.target.clone()),
        Value::Int(q.count as i64),
        Value::Int(q.xp as i64),
        Value::Int(q.gold as i64),
        match &q.item {
            Some(s) => Value::Text(s.clone()),
            None => Value::Null,
        },
        match &q.next {
            Some(s) => Value::Text(s.clone()),
            None => Value::Null,
        },
        Value::Int(q.repeatable as i64),
        Value::Int(q.min_level as i64),
    ]
}
