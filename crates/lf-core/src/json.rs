//! Minimal zero-dependency JSON value type + parser/serializer.
//! Enough for save files and content packs (flat-to-moderately-nested objects).

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, k: &str) -> Option<&Json> {
        if let Json::Obj(p) = self {
            p.iter().find(|(key, _)| key == k).map(|(_, v)| v)
        } else {
            None
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }
    pub fn as_num(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }
    pub fn as_u32(&self) -> Option<u32> {
        self.as_num().map(|n| n.round() as u32)
    }
    pub fn as_arr(&self) -> Option<&Vec<Json>> {
        if let Json::Arr(a) = self { Some(a) } else { None }
    }
    pub fn as_obj(&self) -> Option<&Vec<(String, Json)>> {
        if let Json::Obj(o) = self { Some(o) } else { None }
    }
    /// compact serialize
    pub fn to_string(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }
    fn write(&self, s: &mut String) {
        match self {
            Json::Null => s.push_str("null"),
            Json::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    s.push_str(&format!("{}", *n as i64));
                } else {
                    s.push_str(&format!("{}", n));
                }
            }
            Json::Str(t) => {
                s.push('"');
                for c in t.chars() {
                    match c {
                        '"' => s.push_str("\\\""),
                        '\\' => s.push_str("\\\\"),
                        '\n' => s.push_str("\\n"),
                        '\r' => s.push_str("\\r"),
                        '\t' => s.push_str("\\t"),
                        c if (c as u32) < 0x20 => s.push_str(&format!("\\u{:04x}", c as u32)),
                        c => s.push(c),
                    }
                }
                s.push('"');
            }
            Json::Arr(a) => {
                s.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    v.write(s);
                }
                s.push(']');
            }
            Json::Obj(o) => {
                s.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    Json::Str(k.to_string()).write(s);
                    s.push(':');
                    v.write(s);
                }
                s.push('}');
            }
        }
    }
}

/// parse a JSON document; returns None on error
pub fn parse(s: &str) -> Option<Json> {
    let b = s.as_bytes();
    let mut p = 0usize;
    let v = value(b, &mut p)?;
    skip_ws(b, &mut p);
    if p != b.len() {
        return None;
    }
    Some(v)
}

fn skip_ws(b: &[u8], p: &mut usize) {
    while *p < b.len() && matches!(b[*p], b' ' | b'\t' | b'\n' | b'\r') {
        *p += 1;
    }
}

fn value(b: &[u8], p: &mut usize) -> Option<Json> {
    skip_ws(b, p);
    if *p >= b.len() {
        return None;
    }
    match b[*p] {
        b'{' => object(b, p),
        b'[' => array(b, p),
        b'"' => string(b, p).map(Json::Str),
        b't' => {
            if b[*p..].starts_with(b"true") { *p += 4; Some(Json::Bool(true)) } else { None }
        }
        b'f' => {
            if b[*p..].starts_with(b"false") { *p += 5; Some(Json::Bool(false)) } else { None }
        }
        b'n' => {
            if b[*p..].starts_with(b"null") { *p += 4; Some(Json::Null) } else { None }
        }
        _ => number(b, p),
    }
}

fn object(b: &[u8], p: &mut usize) -> Option<Json> {
    *p += 1; // {
    let mut out = Vec::new();
    skip_ws(b, p);
    if *p < b.len() && b[*p] == b'}' {
        *p += 1;
        return Some(Json::Obj(out));
    }
    loop {
        skip_ws(b, p);
        let k = string(b, p)?;
        skip_ws(b, p);
        if *p >= b.len() || b[*p] != b':' {
            return None;
        }
        *p += 1;
        let v = value(b, p)?;
        out.push((k, v));
        skip_ws(b, p);
        if *p >= b.len() {
            return None;
        }
        match b[*p] {
            b',' => {
                *p += 1;
            }
            b'}' => {
                *p += 1;
                return Some(Json::Obj(out));
            }
            _ => return None,
        }
    }
}

fn array(b: &[u8], p: &mut usize) -> Option<Json> {
    *p += 1; // [
    let mut out = Vec::new();
    skip_ws(b, p);
    if *p < b.len() && b[*p] == b']' {
        *p += 1;
        return Some(Json::Arr(out));
    }
    loop {
        let v = value(b, p)?;
        out.push(v);
        skip_ws(b, p);
        if *p >= b.len() {
            return None;
        }
        match b[*p] {
            b',' => {
                *p += 1;
            }
            b']' => {
                *p += 1;
                return Some(Json::Arr(out));
            }
            _ => return None,
        }
    }
}

fn string(b: &[u8], p: &mut usize) -> Option<String> {
    if *p >= b.len() || b[*p] != b'"' {
        return None;
    }
    *p += 1;
    let mut out = String::new();
    while *p < b.len() {
        let c = b[*p];
        *p += 1;
        match c {
            b'"' => return Some(out),
            b'\\' => {
                if *p >= b.len() {
                    return None;
                }
                let e = b[*p];
                *p += 1;
                match e {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b'u' => {
                        if *p + 4 > b.len() {
                            return None;
                        }
                        let hex = std::str::from_utf8(&b[*p..*p + 4]).ok()?;
                        let cp = u32::from_str_radix(hex, 16).ok()?;
                        *p += 4;
                        out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                    }
                    _ => return None,
                }
            }
            _ => {
                // utf-8 continuation: copy the byte sequence
                let start = *p - 1;
                while *p < b.len() && (b[*p] & 0xC0) == 0x80 {
                    *p += 1;
                }
                let chunk = &b[start..*p];
                out.push_str(std::str::from_utf8(chunk).ok()?);
            }
        }
    }
    None
}

fn number(b: &[u8], p: &mut usize) -> Option<Json> {
    let start = *p;
    if *p < b.len() && matches!(b[*p], b'-' | b'+') {
        *p += 1;
    }
    while *p < b.len() && (b[*p].is_ascii_digit() || matches!(b[*p], b'.' | b'e' | b'E' | b'+' | b'-')) {
        *p += 1;
    }
    let s = std::str::from_utf8(&b[start..*p]).ok()?;
    s.parse::<f64>().ok().map(Json::Num)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let j = Json::Obj(vec![
            ("a".into(), Json::Num(1.0)),
            ("b".into(), Json::Arr(vec![Json::Str("x".into()), Json::Bool(true)])),
        ]);
        let s = j.to_string();
        let p = parse(&s).unwrap();
        assert_eq!(p, j);
    }
}
