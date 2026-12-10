//! Shared JSON parser and strict field helpers for the v1 and v2 files.
//!
//! Both formats are read by the same small parser so error positions, duplicate
//! key handling and string escaping stay identical. No third-party serializer
//! is involved.

#[allow(dead_code)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

pub(crate) fn parse(text: &str) -> Result<Json, String> {
    Parser::parse(text)
}

/// Append one JSON string literal. Control characters are always escaped.
pub(crate) fn push_string(output: &mut String, value: &str) {
    output.push('"');
    for ch in value.chars() {
        match ch {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{8}' => output.push_str("\\b"),
            '\u{c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                output.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => output.push(ch),
        }
    }
    output.push('"');
}

pub(crate) fn reject_unknown(
    fields: &[(String, Json)],
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    for (key, _) in fields {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{context}包含未知字段「{key}」。"));
        }
    }
    Ok(())
}

pub(crate) fn field<'a>(
    fields: &'a [(String, Json)],
    name: &str,
    context: &str,
) -> Result<&'a Json, String> {
    fields
        .iter()
        .find(|entry| entry.0 == name)
        .map(|entry| &entry.1)
        .ok_or_else(|| format!("{context}缺少字段「{name}」。"))
}

pub(crate) fn optional_field<'a>(fields: &'a [(String, Json)], name: &str) -> Option<&'a Json> {
    fields
        .iter()
        .find(|entry| entry.0 == name)
        .map(|entry| &entry.1)
}

pub(crate) fn as_string<'a>(value: &'a Json, context: &str) -> Result<&'a str, String> {
    match value {
        Json::String(text) => Ok(text),
        _ => Err(format!("{context}必须是字符串。")),
    }
}

struct Parser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn parse(input: &'a str) -> Result<Json, String> {
        let mut parser = Self { input, pos: 0 };
        parser.skip_ws();
        if parser.peek().is_none() {
            return Err(parser.error("配置为空"));
        }
        let value = parser.parse_value(0)?;
        parser.skip_ws();
        if parser.pos != input.len() {
            return Err(parser.error("顶层值之后还有多余内容"));
        }
        Ok(value)
    }

    fn error(&self, message: &str) -> String {
        format!("配置 JSON 损坏：第 {} 字节附近{message}。", self.pos + 1)
    }

    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > 64 {
            return Err(self.error("嵌套层级过深"));
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => Ok(Json::String(self.parse_string()?)),
            Some(b't') => {
                self.expect_literal("true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.expect_literal("false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.expect_literal("null")?;
                Ok(Json::Null)
            }
            Some(b'-') | Some(b'0'..=b'9') => Ok(Json::Number(self.parse_number()?)),
            _ => Err(self.error("无效的值")),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Json, String> {
        self.bump();
        self.skip_ws();
        let mut fields = Vec::new();
        if self.peek() == Some(b'}') {
            self.bump();
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.error("对象键必须是字符串"));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bump() != Some(b':') {
                return Err(self.error("对象键后缺少冒号"));
            }
            let value = self.parse_value(depth)?;
            if fields.iter().any(|entry: &(String, Json)| entry.0 == key) {
                return Err(self.error(&format!("重复的键「{key}」")));
            }
            fields.push((key, value));
            self.skip_ws();
            match self.bump() {
                Some(b',') => {}
                Some(b'}') => break,
                _ => return Err(self.error("对象成员之间缺少逗号或右花括号")),
            }
        }
        Ok(Json::Object(fields))
    }

    fn parse_array(&mut self, depth: usize) -> Result<Json, String> {
        self.bump();
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.bump();
            return Ok(Json::Array(items));
        }
        loop {
            let value = self.parse_value(depth)?;
            items.push(value);
            self.skip_ws();
            match self.bump() {
                Some(b',') => {}
                Some(b']') => break,
                _ => return Err(self.error("数组元素之间缺少逗号或右方括号")),
            }
        }
        Ok(Json::Array(items))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.bump() != Some(b'"') {
            return Err(self.error("字符串必须以引号开始"));
        }
        let mut output = String::new();
        loop {
            let byte = match self.peek() {
                Some(byte) => byte,
                None => return Err(self.error("字符串未闭合")),
            };
            match byte {
                b'"' => {
                    self.bump();
                    return Ok(output);
                }
                b'\\' => {
                    self.bump();
                    self.parse_escape(&mut output)?;
                }
                0x00..=0x1f => {
                    return Err(self.error("字符串包含未转义的控制字符"));
                }
                0x20..=0x7f => {
                    output.push(byte as char);
                    self.bump();
                }
                _ => {
                    let ch = self.input[self.pos..]
                        .chars()
                        .next()
                        .ok_or_else(|| self.error("字符串中的 UTF-8 无效"))?;
                    output.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn parse_escape(&mut self, output: &mut String) -> Result<(), String> {
        let byte = match self.bump() {
            Some(byte) => byte,
            None => return Err(self.error("字符串转义不完整")),
        };
        match byte {
            b'"' => output.push('"'),
            b'\\' => output.push('\\'),
            b'/' => output.push('/'),
            b'b' => output.push('\u{8}'),
            b'f' => output.push('\u{c}'),
            b'n' => output.push('\n'),
            b'r' => output.push('\r'),
            b't' => output.push('\t'),
            b'u' => {
                let first = self.parse_hex4()?;
                let code = if (0xD800..=0xDBFF).contains(&first) {
                    if self.bump() != Some(b'\\') || self.bump() != Some(b'u') {
                        return Err(self.error("Unicode 代理项不完整"));
                    }
                    let second = self.parse_hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&second) {
                        return Err(self.error("Unicode 代理项无效"));
                    }
                    0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                } else if (0xDC00..=0xDFFF).contains(&first) {
                    return Err(self.error("Unicode 代理项无效"));
                } else {
                    first
                };
                let ch = char::from_u32(code).ok_or_else(|| self.error("Unicode 码点无效"))?;
                output.push(ch);
            }
            _ => return Err(self.error("无效的字符串转义")),
        }
        Ok(())
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..4 {
            let byte = self
                .bump()
                .ok_or_else(|| self.error("Unicode 转义不完整"))?;
            let digit = (byte as char)
                .to_digit(16)
                .ok_or_else(|| self.error("Unicode 转义包含非十六进制字符"))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<String, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.bump();
        }
        match self.peek() {
            Some(b'0') => {
                self.bump();
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.error("数字不能有前导零"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.bump();
                }
            }
            _ => return Err(self.error("数字格式无效")),
        }
        if self.peek() == Some(b'.') {
            self.bump();
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("小数点后缺少数字"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.bump();
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("指数部分缺少数字"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.bump();
            }
        }
        Ok(self.input[start..self.pos].to_string())
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), String> {
        let bytes = self.input.as_bytes();
        if bytes.get(self.pos..self.pos + literal.len()) == Some(literal.as_bytes()) {
            self.pos += literal.len();
            Ok(())
        } else {
            Err(self.error("无效的字面量"))
        }
    }
}
