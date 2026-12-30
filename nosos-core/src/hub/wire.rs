// SPDX-License-Identifier: MPL-2.0
//! The flat, bounded JSON subset used by the desktop Hub v1 protocol.
#![forbid(unsafe_code)]
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
};

#[derive(Clone, Copy)]
pub enum Mode {
    Select,
    Request,
    Recent,
}

impl Mode {
    /// Arguments after the program name. No other combination is private.
    pub fn from_args(args: &[std::ffi::OsString]) -> Option<Self> {
        let [flag] = args else { return None };
        match flag.to_str()? {
            "--hub-select" => Some(Self::Select),
            "--hub-request" => Some(Self::Request),
            "--hub-recent" => Some(Self::Recent),
            _ => None,
        }
    }
}

// Only flat JSON objects are valid in v1. No recursive descent, arbitrary
// number conversions, or normalization of duplicate (even escaped) keys.
#[derive(Debug, PartialEq)]
enum Value {
    Text(String),
    Number(u64),
    True,
    False,
}
struct Json<'a>(&'a str);

impl Json<'_> {
    fn ws(&mut self) {
        self.0 = self.0.trim_start_matches([' ', '\r', '\n', '\t']);
    }

    fn take(&mut self, token: &str) -> Option<()> {
        self.0 = self.0.strip_prefix(token)?;
        Some(())
    }

    fn next(&mut self) -> Option<char> {
        let mut chars = self.0.chars();
        let ch = chars.next()?;
        self.0 = chars.as_str();
        Some(ch)
    }

    fn hex(&mut self) -> Option<u32> {
        let (digits, rest) = self.0.split_at_checked(4)?;
        if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.0 = rest;
        u32::from_str_radix(digits, 16).ok()
    }

    fn escape(&mut self) -> Option<char> {
        Some(match self.next()? {
            ch @ ('"' | '\\' | '/') => ch,
            'b' => '\x08',
            'f' => '\x0c',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'u' => {
                let high = self.hex()?;
                if (0xd800..=0xdbff).contains(&high) {
                    self.take("\\u")?;
                    let low = self.hex()?;
                    if !(0xdc00..=0xdfff).contains(&low) {
                        return None;
                    }
                    char::from_u32(0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00))?
                } else {
                    char::from_u32(high)?
                }
            }
            _ => return None,
        })
    }

    fn string(&mut self) -> Option<String> {
        self.take("\"")?;
        let mut out = String::new();
        loop {
            match self.next()? {
                '"' => return Some(out),
                '\\' => out.push(self.escape()?),
                '\0'..='\x1f' => return None,
                ch => out.push(ch),
            }
        }
    }

    fn value(&mut self) -> Option<Value> {
        match self.0.as_bytes().first()? {
            b'"' => Some(Value::Text(self.string()?)),
            b't' => self.take("true").map(|()| Value::True),
            b'f' => self.take("false").map(|()| Value::False),
            b'0'..=b'9' => {
                let len = self.0.bytes().take_while(u8::is_ascii_digit).count();
                let (digits, rest) = self.0.split_at(len);
                if len > 1 && digits.starts_with('0') {
                    return None;
                }
                self.0 = rest;
                Some(Value::Number(digits.parse().ok()?))
            }
            _ => None,
        }
    }

    fn object(mut self) -> Option<BTreeMap<String, Value>> {
        let mut fields = BTreeMap::new();
        self.ws();
        self.take("{")?;
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            self.take(":")?;
            self.ws();
            if fields.len() == 7 || fields.insert(key, self.value()?).is_some() {
                return None;
            }
            self.ws();
            if self.take("}").is_some() {
                break;
            }
            self.take(",")?;
        }
        self.ws();
        self.0.is_empty().then_some(fields)
    }
}

pub(super) fn uuid(text: &str) -> bool {
    text.len() == 36
        && text != "00000000-0000-0000-0000-000000000000"
        && text.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

fn reference(text: &str) -> Option<()> {
    let mut parts = text.strip_prefix("maktab://open/")?.split('/');
    (matches!(parts.next()?, "us" | "eu" | "me-ksa")
        && uuid(parts.next()?)
        && uuid(parts.next()?)
        && parts.next().is_none())
    .then_some(())
}

pub enum Action {
    Status,
    Wake(u64),
    OpenRef(String),
    Recent(String),
}

/// Valid syntax confers no authority over a document or local grant.
pub struct Request {
    id: String,
    pub expires: u64,
    pub handle: String,
    pub action: Action,
}

pub enum Outcome {
    Accepted(Option<u32>),
    Rejected,
    Busy,
}

impl Request {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Selection has empty stdin. The two other modes have exactly one frame.
    pub fn read(mode: Mode, mut input: impl Read) -> Option<Self> {
        let mut prefix = [0; 4];
        input.read_exact(&mut prefix).ok()?;
        let len = u32::from_be_bytes(prefix) as usize;
        if !(1..=65536).contains(&len) {
            return None;
        }
        let mut body = vec![0; len];
        input.read_exact(&mut body).ok()?;
        if input.read(&mut [0]).ok()? != 0 {
            return None;
        }
        let mut fields = Json(std::str::from_utf8(&body).ok()?).object()?;
        let Value::Number(1) = fields.remove("v")? else {
            return None;
        };
        let Value::Text(id) = fields.remove("request_id")? else {
            return None;
        };
        let Value::Text(handle) = fields.remove("scope_handle")? else {
            return None;
        };
        let Value::Number(expires) = fields.remove("expires")? else {
            return None;
        };
        if !uuid(&id) || !uuid(&handle) {
            return None;
        }
        let action = match mode {
            Mode::Select => return None,
            Mode::Recent => {
                let Value::Text(book) = fields.remove("bookmark")? else {
                    return None;
                };
                if !uuid(&book) {
                    return None;
                }
                Action::Recent(book)
            }
            Mode::Request => {
                let Value::Text(app) = fields.remove("target_app")? else {
                    return None;
                };
                if app != "nosos" {
                    return None;
                }
                let Value::Text(kind) = fields.remove("kind")? else {
                    return None;
                };
                match kind.as_str() {
                    "Status" => Action::Status,
                    "Wake" => {
                        let Value::Number(seq) = fields.remove("change_seq")? else {
                            return None;
                        };
                        Action::Wake(seq)
                    }
                    "OpenRef" => {
                        let Value::Text(url) = fields.remove("reference")? else {
                            return None;
                        };
                        reference(&url)?;
                        Action::OpenRef(url)
                    }
                    _ => return None,
                }
            }
        };
        fields.is_empty().then_some(Self {
            id,
            expires,
            handle,
            action,
        })
    }

    pub fn write_reply(&self, mut output: impl Write, outcome: &Outcome) -> io::Result<()> {
        let (result, count) = match outcome {
            Outcome::Accepted(n) => ("Accepted", *n),
            Outcome::Rejected => ("Rejected", None),
            Outcome::Busy => ("Busy", None),
        };
        let extra = count
            .map(|n| format!(r#","pending_count":{n}"#))
            .unwrap_or_default();
        // id is private and can only contain canonical UUID characters.
        let body = format!(
            r#"{{"v":1,"request_id":"{}","result":"{result}"{extra}}}"#,
            self.id
        );
        output.write_all(&(body.len() as u32).to_be_bytes())?;
        output.write_all(body.as_bytes())?;
        output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reply_shape_and_correlation() {
        let request = Request {
            id: "11111111-1111-1111-1111-111111111111".into(),
            expires: 100,
            handle: "22222222-2222-2222-2222-222222222222".into(),
            action: Action::Status,
        };
        for (outcome, tail) in [
            (
                Outcome::Accepted(Some(3)),
                r#""Accepted","pending_count":3"#,
            ),
            (Outcome::Accepted(None), r#""Accepted""#),
            (Outcome::Busy, r#""Busy""#),
            (Outcome::Rejected, r#""Rejected""#),
        ] {
            let mut frame = Vec::new();
            request.write_reply(&mut frame, &outcome).unwrap();
            let expected = format!(
                r#"{{"v":1,"request_id":"{}","result":{tail}}}"#,
                request.id()
            );
            assert_eq!(frame[..4], (expected.len() as u32).to_be_bytes());
            assert_eq!(&frame[4..], expected.as_bytes());
        }
    }

    #[test]
    fn escapes_and_scalars() {
        let fields = Json(r#"{"text":"\uD83D\uDE00\/\n","a":true,"b":false}"#)
            .object()
            .unwrap();
        assert_eq!(fields["text"], Value::Text("\u{1f600}/\n".into()));
        assert_eq!(fields["a"], Value::True);
        assert_eq!(fields["b"], Value::False);
        for invalid in [
            r#"{"k":0,"\u006b":1}"#,
            r#"{"x":"\uDC00"}"#,
            r#"{"x":"\uD800"}"#,
            r#"{"x":"\uD800\u0041"}"#,
        ] {
            assert!(Json(invalid).object().is_none());
        }
    }
}
