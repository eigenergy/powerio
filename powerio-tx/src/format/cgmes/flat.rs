//! Borrowed events for the common flat spelling of IEC 61970-552.
//!
//! quick-xml reads the root and its namespace bindings. Below it we only
//! recognize objects with a single RDF identity, and text or reference
//! properties under those objects. No namespace changes, nested content or
//! processing instructions. The electrical converter discards partial results
//! and retries with the general reader on any mismatch. The profile view
//! rejects unsupported shapes and decodes literal references itself.

use memchr::{memchr2, memchr3};
use quick_xml::Reader;
use quick_xml::events::Event;

use super::xml::{MD_NS, RDF_NS};

pub(super) enum Item<'a> {
    Object {
        class: &'a str,
        id: &'a str,
        definition: bool,
    },
    Text {
        name: &'a str,
        value: &'a str,
    },
    Reference {
        name: &'a str,
        target: &'a str,
    },
}

#[derive(Clone, Default)]
pub(super) struct Namespaces {
    md: bool,
    pub(super) cim: Option<String>,
    eu: bool,
    entsoe: bool,
}

impl Namespaces {
    pub(super) fn root(xml: &str) -> Option<(Self, &str)> {
        let (ns, body) = Self::start(xml)?;
        Some((ns, Self::end(body)?))
    }

    pub(super) fn end(body: &str) -> Option<&str> {
        body.trim_end_matches([' ', '\r', '\n', '\t'])
            .strip_suffix('>')?
            .trim_end_matches([' ', '\r', '\n', '\t'])
            .strip_suffix("</rdf:RDF")
    }

    pub(super) fn start(xml: &str) -> Option<(Self, &str)> {
        let mut reader = Reader::from_str(xml);
        let mut ns = Self::default();
        let mut rdf = false;
        loop {
            match reader.read_event().ok()? {
                Event::Start(root) if root.name().as_ref() == "rdf:RDF" => {
                    for attr in root.attributes() {
                        let attr = attr.ok()?;
                        match (attr.key.as_ref(), attr.value.as_ref()) {
                            ("xmlns:rdf", RDF_NS) => rdf = true,
                            ("xmlns:md", MD_NS) => ns.md = true,
                            (
                                "xmlns:cim",
                                uri @ ("http://iec.ch/TC57/CIM100#"
                                | "http://iec.ch/TC57/2013/CIM-schema-cim16#"),
                            ) => ns.cim = Some(uri.to_owned()),
                            ("xmlns:eu", "http://iec.ch/TC57/CIM100-European#") => ns.eu = true,
                            ("xmlns:entsoe", "http://entsoe.eu/CIM/SchemaExtension/3/1#") => {
                                ns.entsoe = true;
                            }
                            _ => return None,
                        }
                    }
                    let offset = usize::try_from(reader.buffer_position()).ok()?;
                    return rdf.then_some((ns, xml.get(offset..)?));
                }
                Event::Decl(decl) => {
                    if decl.version().ok()? != "1.0" {
                        return None;
                    }
                    if let Some(encoding) = decl.encoding()
                        && !encoding.ok()?.eq_ignore_ascii_case("utf-8")
                    {
                        return None;
                    }
                }
                Event::Text(t) if t.trim().is_empty() => {}
                _ => return None,
            }
        }
    }

    fn accepts(&self, name: &str) -> bool {
        let Some((prefix, local)) = name.split_once(':') else {
            return false;
        };
        let bound = match prefix {
            "cim" => self.cim.is_some(),
            "md" => self.md,
            "eu" => self.eu,
            "entsoe" => self.entsoe,
            _ => false,
        };
        bound
            && local
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
            && local
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    }
}

fn whitespace(input: &str) -> &str {
    let mut n = 0;
    while matches!(input.as_bytes().get(n), Some(b' ' | b'\r' | b'\n' | b'\t')) {
        n += 1;
    }
    &input[n..]
}

fn tag(input: &str) -> Option<(&str, &str)> {
    let input = input.strip_prefix('<')?;
    let end = memchr2(b'>', b' ', input.as_bytes())?;
    let end = memchr3(b'\n', b'\r', b'\t', &input.as_bytes()[..end]).unwrap_or(end);
    let (name, tail) = input.split_at(end);
    Some((name, whitespace(tail)))
}

fn quoted<const ENTITIES: bool>(input: &str) -> Option<(&str, &str)> {
    let input = whitespace(whitespace(input).strip_prefix('=')?).strip_prefix('"')?;
    let end = if ENTITIES {
        memchr2(b'"', b'<', input.as_bytes())?
    } else {
        memchr3(b'"', b'&', b'<', input.as_bytes())?
    };
    let (value, rest) = input.split_at(end);
    if !ENTITIES && memchr3(b'\n', b'\r', b'\t', value.as_bytes()).is_some() {
        return None;
    }
    Some((value, whitespace(rest.strip_prefix('"')?)))
}

fn close<'a>(input: &'a str, name: &str) -> Option<&'a str> {
    whitespace(input.strip_prefix("</")?.strip_prefix(name)?).strip_prefix('>')
}

/// Return the CIM namespace actually used by the document. Declarations
/// alone must not count towards version detection.
pub(super) fn visit<'a>(xml: &'a str, mut emit: impl FnMut(Item<'a>)) -> Option<String> {
    let (ns, body) = Namespaces::root(xml)?;
    if section::<false>(&ns, body, &mut emit)? {
        ns.cim
    } else {
        None
    }
}

/// A complete sequence of objects (possibly a subset of a large profile).
pub(super) fn section<'a, const ENTITIES: bool>(
    ns: &Namespaces,
    mut rest: &'a str,
    mut emit: impl FnMut(Item<'a>),
) -> Option<bool> {
    let mut used_cim = false;
    // Most names occur on thousands of consecutive objects. Check the
    // spelling and namespace once per slot, comparing the entire name on hits.
    let mut known = [""; 256];
    loop {
        rest = whitespace(rest);
        if rest.is_empty() {
            return Some(used_cim);
        }
        let (class, attrs) = tag(rest)?;
        if !ns.accepts(class) {
            return None;
        }
        used_cim |= class.starts_with("cim:");
        let (definition, raw) = if let Some(id) = attrs.strip_prefix("rdf:ID") {
            (true, id)
        } else {
            (false, attrs.strip_prefix("rdf:about")?)
        };
        let (id, tail) = quoted::<ENTITIES>(raw)?;
        emit(Item::Object {
            class,
            id,
            definition,
        });
        if let Some(next) = tail.strip_prefix("/>") {
            rest = next;
            continue;
        }
        rest = tail.strip_prefix('>')?;
        loop {
            rest = whitespace(rest);
            if rest.starts_with("</") {
                rest = close(rest, class)?;
                break;
            }
            let (name, tail) = tag(rest)?;
            let slot = name_slot(name);
            if name.is_empty() {
                return None;
            }
            if known[slot] != name {
                if !ns.accepts(name) {
                    return None;
                }
                known[slot] = name;
            }
            used_cim |= name.starts_with("cim:");
            if let Some(text) = tail.strip_prefix('>') {
                let end = if ENTITIES {
                    memchr::memchr(b'<', text.as_bytes())?
                } else {
                    memchr3(b'<', b'&', b'\r', text.as_bytes())?
                };
                let (value, tail) = text.split_at(end);
                rest = close(tail, name)?;
                emit(Item::Text { name, value });
            } else {
                let (target, tail) = quoted::<ENTITIES>(tail.strip_prefix("rdf:resource")?)?;
                rest = tail.strip_prefix("/>")?;
                emit(Item::Reference { name, target });
            }
        }
    }
}

/// Index into a bounded cache, never used as an identity.
pub(super) fn name_slot(name: &str) -> usize {
    let bytes = name.as_bytes();
    ((bytes.len() & 255) * 17
        + usize::from(*bytes.last().unwrap_or(&0))
        + usize::from(*bytes.get(5).unwrap_or(&0)) * 3)
        & 255
}
