//! Unity's YAML dialect (`.prefab`, `.mat`, `.asset`, `.anim`, `.controller`, `.unity`).
//!
//! A file is a list of documents, each `--- !u!<class ID> &<file ID>[ stripped]` followed by
//! one root key (the class name) holding a block mapping. Unity writes a small YAML subset:
//! block mappings, block sequences whose `-` sits at the parent key's indent, flow mappings
//! and sequences on one line (`{fileID: 0}`, `[]`), plain scalars that wrap onto more-indented
//! lines, and single/double quoted scalars. Arrays of numbers are often packed as one hex
//! string (`m_IndexBuffer: 0000010002…`); this parser keeps them as scalars and
//! [`crate::to_value`] decodes them with the type tree.

use std::fmt;

/// A YAML node.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// A scalar, unquoted and unescaped.
    Scalar(String),
    /// A sequence.
    Seq(Vec<Node>),
    /// A mapping, in file order.
    Map(Vec<(String, Node)>),
}

impl Node {
    /// The value of `key` in a mapping.
    pub fn get(&self, key: &str) -> Option<&Node> {
        match self {
            Node::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The scalar text.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Node::Scalar(s) => Some(s),
            _ => None,
        }
    }

    /// A scalar parsed as an integer.
    pub fn as_i64(&self) -> Option<i64> {
        self.as_str()?.parse().ok()
    }

    /// The items of a sequence (an empty mapping or scalar counts as no items).
    pub fn items(&self) -> &[Node] {
        match self {
            Node::Seq(s) => s,
            _ => &[],
        }
    }
}

/// One `--- !u!` document.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// Unity class ID (`!u!43` → 43).
    pub class_id: i32,
    /// Local file ID (`&4300000`).
    pub file_id: i64,
    /// `stripped`: a placeholder for an object of a prefab instance.
    pub stripped: bool,
    /// Root key: the class name (`Mesh`), or the script class for some MonoBehaviours.
    pub type_name: String,
    /// The object's fields.
    pub body: Node,
}

/// A parse error with its 1-based line.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    /// Line number.
    pub line: usize,
    /// What went wrong.
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

struct Line<'a> {
    /// 1-based line number.
    no: usize,
    indent: usize,
    /// Text after the indent, without trailing whitespace.
    text: &'a str,
}

struct Parser<'a> {
    lines: Vec<Line<'a>>,
    pos: usize,
}

/// Parses a Unity YAML file into its documents.
pub fn parse(text: &str) -> Result<Vec<Document>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut docs = Vec::new();
    let mut header: Option<(usize, &str)> = None;
    let mut body: Vec<Line<'_>> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let no = i + 1;
        if raw.starts_with("--- ") {
            if let Some(h) = header.take() {
                docs.push(document(h, std::mem::take(&mut body))?);
            }
            header = Some((no, raw));
            continue;
        }
        if header.is_none() || raw.starts_with('%') {
            continue;
        }
        let trimmed = raw.trim_end();
        let content = trimmed.trim_start_matches(' ');
        if content.is_empty() {
            continue;
        }
        body.push(Line {
            no,
            indent: trimmed.len() - content.len(),
            text: content,
        });
    }
    if let Some(h) = header {
        docs.push(document(h, body)?);
    }
    Ok(docs)
}

/// Parses a header-less YAML mapping, such as a `.meta` file.
pub fn parse_mapping(text: &str) -> Result<Node> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        if raw.starts_with('%') || raw.starts_with("---") {
            continue;
        }
        let trimmed = raw.trim_end();
        let content = trimmed.trim_start_matches(' ');
        if content.is_empty() {
            continue;
        }
        lines.push(Line {
            no: i + 1,
            indent: trimmed.len() - content.len(),
            text: content,
        });
    }
    let mut p = Parser { lines, pos: 0 };
    let node = p.block(0)?;
    if let Some(l) = p.peek() {
        return err(l.no, "unexpected text after the mapping");
    }
    Ok(node)
}

fn err<T>(line: usize, message: impl Into<String>) -> Result<T> {
    Err(Error {
        line,
        message: message.into(),
    })
}

fn document((no, header): (usize, &str), lines: Vec<Line<'_>>) -> Result<Document> {
    // `--- !u!43 &4300000` or `--- !u!1001 &100100000 stripped`.
    let mut parts = header[4..].split_whitespace();
    let class_id = parts
        .next()
        .and_then(|t| t.strip_prefix("!u!"))
        .and_then(|t| t.parse().ok());
    let file_id = parts
        .next()
        .and_then(|t| t.strip_prefix('&'))
        .and_then(|t| t.parse().ok());
    let (Some(class_id), Some(file_id)) = (class_id, file_id) else {
        return err(no, format!("bad document header {header:?}"));
    };
    let stripped = parts.next() == Some("stripped");
    let mut p = Parser { lines, pos: 0 };
    let root = p.block(0)?;
    let Node::Map(mut m) = root else {
        return err(no, "document is not a mapping");
    };
    if m.len() != 1 {
        return err(no, "document must have one root key");
    }
    let (type_name, body) = m.remove(0);
    Ok(Document {
        class_id,
        file_id,
        stripped,
        type_name,
        body,
    })
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Line<'a>> {
        self.lines.get(self.pos)
    }

    /// Parses the block node starting at the current line, which has `indent`.
    fn block(&mut self, indent: usize) -> Result<Node> {
        match self.peek() {
            Some(l) if l.indent == indent && is_seq_item(l.text) => self.seq(indent),
            Some(l) if l.indent == indent => self.map(indent),
            _ => Ok(Node::Map(Vec::new())),
        }
    }

    fn map(&mut self, indent: usize) -> Result<Node> {
        let mut entries = Vec::new();
        while let Some(l) = self.peek() {
            if l.indent != indent || is_seq_item(l.text) {
                if l.indent > indent {
                    return err(l.no, "unexpected indentation");
                }
                break;
            }
            let (no, text) = (l.no, l.text);
            self.pos += 1;
            let (key, rest) = split_key(text).ok_or_else(|| Error {
                line: no,
                message: format!("expected `key:` in {text:?}"),
            })?;
            let value = self.value_after_key(no, indent, rest)?;
            entries.push((key, value));
        }
        Ok(Node::Map(entries))
    }

    /// The value of a `key: rest` line whose key sits at `indent`.
    fn value_after_key(&mut self, no: usize, indent: usize, rest: &str) -> Result<Node> {
        if !rest.is_empty() {
            return self.inline(no, indent, rest);
        }
        match self.peek() {
            // Unity puts a mapping's sequence items at the key's own indent.
            Some(n) if n.indent == indent && is_seq_item(n.text) => self.seq(indent),
            Some(n) if n.indent > indent => {
                let child = n.indent;
                self.block(child)
            }
            _ => Ok(Node::Scalar(String::new())),
        }
    }

    fn seq(&mut self, indent: usize) -> Result<Node> {
        let mut items = Vec::new();
        while let Some(l) = self.peek() {
            if l.indent != indent || !is_seq_item(l.text) {
                break;
            }
            let (no, text) = (l.no, l.text);
            self.pos += 1;
            let rest = text[1..].trim_start_matches(' ');
            // Content after `- ` starts at this column.
            let item_indent = indent + (text.len() - rest.len());
            if rest.is_empty() {
                items.push(match self.peek() {
                    Some(n) if n.indent > indent => {
                        let child = n.indent;
                        self.block(child)?
                    }
                    _ => Node::Scalar(String::new()),
                });
            } else if is_seq_item(rest) {
                return err(no, "nested inline sequences are not supported");
            } else if let Some((key, krest)) = split_key(rest).filter(|_| !starts_flow(rest)) {
                // `- key: value` starts a mapping whose keys sit at item_indent.
                let first = self.value_after_key(no, item_indent, krest)?;
                let Node::Map(mut more) = self.map_continuation(item_indent)? else {
                    unreachable!()
                };
                more.insert(0, (key, first));
                items.push(Node::Map(more));
            } else {
                items.push(self.inline(no, item_indent, rest)?);
            }
        }
        Ok(Node::Seq(items))
    }

    fn map_continuation(&mut self, indent: usize) -> Result<Node> {
        match self.peek() {
            Some(l) if l.indent == indent && !is_seq_item(l.text) => self.map(indent),
            _ => Ok(Node::Map(Vec::new())),
        }
    }

    /// A value written on the same line as its key or dash; may continue on more-indented
    /// lines (wrapped plain scalars, multi-line quoted scalars and flow collections).
    fn inline(&mut self, no: usize, indent: usize, first: &str) -> Result<Node> {
        let mut text = first.to_string();
        let complete = |t: &str| match t.as_bytes()[0] {
            b'{' | b'[' => flow_complete(t),
            b'\'' | b'"' => quoted_complete(t),
            _ => true,
        };
        let plain = !matches!(first.as_bytes()[0], b'{' | b'[' | b'\'' | b'"');
        while let Some(l) = self.peek() {
            if l.indent <= indent {
                break;
            }
            if plain || !complete(&text) {
                // Folded: a line break becomes a space (quoted: unless escaped, see below).
                text.push(' ');
                text.push_str(l.text);
                self.pos += 1;
            } else {
                break;
            }
        }
        if !complete(&text) {
            return err(no, "unterminated flow collection or quoted scalar");
        }
        let mut f = Flow {
            s: text.as_bytes(),
            i: 0,
            no,
        };
        let node = f.node(true)?;
        f.ws();
        if f.i != f.s.len() {
            return err(no, format!("trailing text after value: {:?}", &text[f.i..]));
        }
        Ok(node)
    }
}

fn is_seq_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn starts_flow(text: &str) -> bool {
    matches!(text.as_bytes().first(), Some(b'{' | b'[' | b'\'' | b'"'))
}

/// Splits `key: rest` / `key:` (plain or quoted key).
fn split_key(text: &str) -> Option<(String, &str)> {
    if let Some(q @ (b'\'' | b'"')) = text.as_bytes().first().copied() {
        let mut f = Flow {
            s: text.as_bytes(),
            i: 0,
            no: 0,
        };
        let key = f.quoted(q).ok()?;
        let rest = text[f.i..].strip_prefix(':')?;
        return (rest.is_empty() || rest.starts_with(' ')).then(|| (key, rest.trim_start()));
    }
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b':' && (i + 1 == b.len() || b[i + 1] == b' ') {
            return Some((text[..i].to_string(), text[i + 1..].trim_start()));
        }
        i += 1;
    }
    None
}

fn flow_complete(t: &str) -> bool {
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match quote {
            Some(b'\'') if c == b'\'' => {
                if b.get(i + 1) == Some(&b'\'') {
                    i += 1;
                } else {
                    quote = None;
                }
            }
            Some(b'"') if c == b'\\' => i += 1,
            Some(b'"') if c == b'"' => quote = None,
            Some(_) => {}
            None => match c {
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth -= 1,
                b'\'' | b'"' => quote = Some(c),
                _ => {}
            },
        }
        i += 1;
    }
    depth == 0 && quote.is_none()
}

fn quoted_complete(t: &str) -> bool {
    let mut f = Flow {
        s: t.as_bytes(),
        i: 0,
        no: 0,
    };
    f.quoted(t.as_bytes()[0]).is_ok()
}

/// Flow-style and scalar parsing over one (joined) logical line.
struct Flow<'s> {
    s: &'s [u8],
    i: usize,
    no: usize,
}

impl Flow<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i] == b' ' {
            self.i += 1;
        }
    }

    fn fail<T>(&self, msg: &str) -> Result<T> {
        err(self.no, format!("{msg} at column {}", self.i + 1))
    }

    /// `top`: a block-context scalar, which runs to the end of the line.
    fn node(&mut self, top: bool) -> Result<Node> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => self.flow_map(),
            Some(b'[') => self.flow_seq(),
            Some(&q @ (b'\'' | b'"')) => Ok(Node::Scalar(self.quoted(q)?)),
            Some(_) => Ok(Node::Scalar(self.plain(top))),
            None => Ok(Node::Scalar(String::new())),
        }
    }

    fn plain(&mut self, top: bool) -> String {
        let start = self.i;
        if top {
            self.i = self.s.len();
        } else {
            while self.i < self.s.len() && !matches!(self.s[self.i], b',' | b'}' | b']') {
                self.i += 1;
            }
        }
        String::from_utf8_lossy(&self.s[start..self.i])
            .trim_end()
            .to_string()
    }

    fn quoted(&mut self, q: u8) -> Result<String> {
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let Some(&c) = self.s.get(self.i) else {
                return self.fail("unterminated quoted scalar");
            };
            self.i += 1;
            if c == q {
                if q == b'\'' && self.s.get(self.i) == Some(&b'\'') {
                    out.push(b'\'');
                    self.i += 1;
                    continue;
                }
                break;
            }
            if q == b'"' && c == b'\\' {
                let Some(&e) = self.s.get(self.i) else {
                    return self.fail("bad escape");
                };
                self.i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b't' => out.push(b'\t'),
                    b'r' => out.push(b'\r'),
                    b'0' => out.push(0),
                    b'\\' | b'"' | b'/' => out.push(e),
                    // An escaped line break (folded with a space by the line joiner).
                    b' ' => {}
                    b'x' | b'u' | b'U' => {
                        let n = match e {
                            b'x' => 2,
                            b'u' => 4,
                            _ => 8,
                        };
                        let hex = self.s.get(self.i..self.i + n);
                        let ch = hex
                            .and_then(|h| std::str::from_utf8(h).ok())
                            .and_then(|h| u32::from_str_radix(h, 16).ok())
                            .and_then(char::from_u32);
                        let Some(ch) = ch else {
                            return self.fail("bad unicode escape");
                        };
                        self.i += n;
                        let mut buf = [0; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    _ => return self.fail("unknown escape"),
                }
                continue;
            }
            out.push(c);
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn flow_map(&mut self) -> Result<Node> {
        self.i += 1;
        let mut entries = Vec::new();
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Node::Map(entries));
                }
                Some(b',') => self.i += 1,
                Some(_) => {
                    let key = match self.s[self.i] {
                        q @ (b'\'' | b'"') => self.quoted(q)?,
                        _ => {
                            let start = self.i;
                            while self.i < self.s.len() && self.s[self.i] != b':' {
                                self.i += 1;
                            }
                            String::from_utf8_lossy(&self.s[start..self.i])
                                .trim()
                                .to_string()
                        }
                    };
                    self.ws();
                    if self.s.get(self.i) != Some(&b':') {
                        return self.fail("expected `:` in flow mapping");
                    }
                    self.i += 1;
                    let v = self.node(false)?;
                    entries.push((key, v));
                }
                None => return self.fail("unterminated flow mapping"),
            }
        }
    }

    fn flow_seq(&mut self) -> Result<Node> {
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(b']') => {
                    self.i += 1;
                    return Ok(Node::Seq(items));
                }
                Some(b',') => self.i += 1,
                Some(_) => items.push(self.node(false)?),
                None => return self.fail("unterminated flow sequence"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Node {
        Node::Scalar(v.into())
    }

    const SAMPLE: &str = "%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!1 &100
GameObject:
  m_Component:
  - component: {fileID: 400}
  - component: {fileID: 500}
  m_Name: 'skirt '
  m_Empty: []
--- !u!21 &2100000 stripped
Material:
  m_Shader: {fileID: 4800000, guid: 2423a0d4, type: 3}
  stringTagMap:
    OriginalKeywords: A B
      C D
    Quoted: \"a\\nb\"
  m_SavedProperties:
    m_TexEnvs:
    - _MainTex:
        m_Texture: {fileID: 0}
        m_Scale: {x: 1, y: 1}
    m_Floats:
    - _Cull: 2
  m_Hex: 00010203
  m_List:
  - 1
  - -Infinity
";

    #[test]
    fn parses_meta_files() {
        let meta = "fileFormatVersion: 2\nguid: 8ad3\nTextureImporter:\n  mipmaps:\n    sRGBTexture: 1\n  platformSettings:\n  - buildTarget: Standalone\n";
        let m = parse_mapping(meta).unwrap();
        assert_eq!(m.get("guid"), Some(&s("8ad3")));
        let ti = m.get("TextureImporter").unwrap();
        assert_eq!(ti.get("mipmaps").unwrap().get("sRGBTexture"), Some(&s("1")));
        assert_eq!(
            ti.get("platformSettings").unwrap().items()[0].get("buildTarget"),
            Some(&s("Standalone"))
        );
    }

    #[test]
    fn parses_unity_documents() {
        let docs = parse(SAMPLE).unwrap();
        assert_eq!(docs.len(), 2);
        let go = &docs[0];
        assert_eq!((go.class_id, go.file_id, go.stripped), (1, 100, false));
        assert_eq!(go.type_name, "GameObject");
        let comps = go.body.get("m_Component").unwrap().items();
        assert_eq!(comps.len(), 2);
        assert_eq!(
            comps[1].get("component").unwrap().get("fileID"),
            Some(&s("500"))
        );
        assert_eq!(go.body.get("m_Name"), Some(&s("skirt ")));
        assert_eq!(go.body.get("m_Empty"), Some(&Node::Seq(vec![])));

        let mat = &docs[1];
        assert!(mat.stripped);
        let shader = mat.body.get("m_Shader").unwrap();
        assert_eq!(shader.get("guid"), Some(&s("2423a0d4")));
        let tags = mat.body.get("stringTagMap").unwrap();
        assert_eq!(tags.get("OriginalKeywords"), Some(&s("A B C D")));
        assert_eq!(tags.get("Quoted"), Some(&s("a\nb")));
        let props = mat.body.get("m_SavedProperties").unwrap();
        let tex = &props.get("m_TexEnvs").unwrap().items()[0];
        let main = tex.get("_MainTex").unwrap();
        assert_eq!(main.get("m_Scale").unwrap().get("y"), Some(&s("1")));
        assert_eq!(
            props.get("m_Floats").unwrap().items()[0].get("_Cull"),
            Some(&s("2"))
        );
        assert_eq!(mat.body.get("m_Hex"), Some(&s("00010203")));
        assert_eq!(
            mat.body.get("m_List"),
            Some(&Node::Seq(vec![s("1"), s("-Infinity")]))
        );
    }
}
