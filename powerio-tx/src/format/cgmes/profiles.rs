//! Read-only, profile-preserving CIM data before electrical conversion.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};

use powerio_core::{ArtifactPath, Destination, EmitResult, Fidelity, MemoryArtifact, Source};
use quick_xml::events::attributes::{Attr, Attribute};

use super::flat::{self, Item};
use super::xml::bare_id;
use super::{extension, format_error, source_error};
use crate::Result;

/// A set of flat CIM16 or CIM100 XML profiles joined by RDF identity.
/// This view preserves the source class, property and profile of each
/// statement. Use the ordinary CGMES parser for the electrical network.
pub struct CimProfiles {
    sections: Vec<Section>,
    hash: RandomState,
    parts: Vec<Part>,
    classes: HashMap<String, Vec<usize>>,
    subjects: usize,
    offsets: Vec<usize>,
}

// Parallel readers compute the sort key while the ID is still hot. The
// final join compares full identifiers on every hash match. A description
// points at a range of rows, including its own class and identity.
struct Part {
    hash: u64,
    section: usize,
    start: u32,
    end: u32,
}

impl Part {
    fn id<'a>(&self, sections: &'a [Section]) -> &'a str {
        bare_id(sections[self.section].value(self.start as usize))
    }

    fn rows(&self) -> std::ops::Range<usize> {
        self.start as usize + 1..self.end as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Definition,
    About,
    Text,
    Resource,
}

struct Tag {
    name: String,
    kind: Kind,
    open: String,
    close: String,
}

impl Tag {
    fn new(kind: Kind, qname: &str) -> Self {
        let (open, close) = match kind {
            Kind::Definition => (format!("<{qname} rdf:ID=\""), format!("</{qname}>\n")),
            Kind::About => (format!("<{qname} rdf:about=\""), format!("</{qname}>\n")),
            Kind::Text => (format!("<{qname}>"), format!("</{qname}>\n")),
            Kind::Resource => (format!("<{qname} rdf:resource=\""), "\"/>\n".to_owned()),
        };
        Self {
            name: qname.strip_prefix("cim:").unwrap_or(qname).to_owned(),
            kind,
            open,
            close,
        }
    }
}

// Each row occupies eight bytes. Its value starts at the preceding row's
// end. The dictionary owns the vocabulary, the arena owns the values.
struct Row {
    tag: u32,
    end: u32,
}

struct Section {
    name: ArtifactPath,
    namespace: String,
    tags: Vec<Tag>,
    rows: Vec<Row>,
    values: String,
    escaped: bool,
}

// XML 1.0 normalizes line breaks before decoding references. A CR from
// a numeric reference must survive the round trip.
fn append_literal(values: &mut String, value: &str) -> bool {
    let normalized;
    let value = if value.contains('\r') {
        normalized = value.replace("\r\n", "\n").replace('\r', "\n");
        &normalized
    } else {
        value
    };
    let Ok(text) = quick_xml::escape::unescape(value) else {
        return false;
    };
    values.push_str(&text);
    true
}

// Normalize before indexing so an escaped fragment joins the same
// subject as its literal spelling in another file.
fn append_attribute(values: &mut String, name: &str, value: &str) -> bool {
    let attr = Attribute::from(Attr::DoubleQ(name, value));
    let Ok(decoded) = crate::format::xml::attribute_value(&attr) else {
        return false;
    };
    values.push_str(&decoded);
    true
}

impl Section {
    fn read(
        index: usize,
        hash: &RandomState,
        (name, ns, xml): Job<'_>,
    ) -> Result<(Self, Vec<Part>)> {
        if xml.len() > u32::MAX as usize {
            return Err(format_error(
                "a CIM XML profile exceeds the 32-bit offset range",
            ));
        }
        let mut parts: Vec<Part> = Vec::with_capacity(xml.len() / 400);
        let mut tags = Vec::new();
        let mut dictionary = HashMap::new();
        let mut rows = Vec::with_capacity(xml.len() / 80);
        let mut values = String::with_capacity(xml.len() / 3);
        let mut known = [("", Kind::Text, 0); 256];
        let escaped = memchr::memchr2(b'&', b'\r', xml.as_bytes()).is_some();
        let mut invalid = false;
        flat::section::<true>(ns, xml, |item| {
            let (kind, qname, value) = match item {
                Item::Object {
                    class,
                    id,
                    definition,
                } => (
                    if definition {
                        Kind::Definition
                    } else {
                        Kind::About
                    },
                    class,
                    id,
                ),
                Item::Text { name, value } => (Kind::Text, name, value),
                Item::Reference { name, target } => (Kind::Resource, name, target),
            };
            let slot = &mut known[flat::name_slot(qname)];
            if slot.0 != qname || slot.1 != kind {
                let tag = *dictionary.entry((kind, qname)).or_insert_with(|| {
                    tags.push(Tag::new(kind, qname));
                    (tags.len() - 1) as u32
                });
                *slot = (qname, kind, tag);
            }
            let tag = slot.2;
            let begin = values.len();
            if kind != Kind::Text {
                invalid |= !append_attribute(&mut values, qname, value);
            } else if escaped {
                invalid |= !append_literal(&mut values, value);
            } else {
                values.push_str(value);
            }
            if matches!(kind, Kind::Definition | Kind::About) {
                let key = bare_id(&values[begin..]);
                invalid |= key.is_empty();
                let start = rows.len() as u32;
                if let Some(last) = parts.last_mut() {
                    last.end = start;
                }
                parts.push(Part {
                    hash: hash.hash_one(key),
                    section: index,
                    start,
                    end: 0,
                });
            }
            rows.push(Row {
                tag,
                end: values.len() as u32,
            });
        })
        .ok_or_else(|| format_error(format!("unsupported flat CIM XML in {name}")))?;
        if invalid
            || values
                .bytes()
                .any(|b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r'))
            || (memchr::memchr(0xef, values.as_bytes()).is_some()
                && values.contains(['\u{fffe}', '\u{ffff}']))
            || memchr::memmem::find(xml.as_bytes(), b"]]>").is_some()
        {
            return Err(format_error(format!(
                "invalid XML text or empty identifier in {name}"
            )));
        }
        let namespace = ns
            .cim
            .clone()
            .ok_or_else(|| format_error("missing CIM namespace"))?;
        if let Some(last) = parts.last_mut() {
            last.end = rows.len() as u32;
        }
        Ok((
            Self {
                name: name.clone(),
                namespace,
                tags,
                rows,
                values,
                escaped,
            },
            parts,
        ))
    }

    fn value(&self, at: usize) -> &str {
        let start = if at == 0 { 0 } else { self.rows[at - 1].end };
        &self.values[start as usize..self.rows[at].end as usize]
    }

    fn encode(sections: &[Self]) -> MemoryArtifact {
        let first = &sections[0];
        let mut xml = String::with_capacity(
            sections
                .iter()
                .map(|s| s.values.len() + 68 * s.rows.len())
                .sum(),
        );
        xml.push_str(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" ",
            "xmlns:md=\"http://iec.ch/TC57/61970-552/ModelDescription/1#\" ",
            "xmlns:eu=\"http://iec.ch/TC57/CIM100-European#\" ",
            "xmlns:entsoe=\"http://entsoe.eu/CIM/SchemaExtension/3/1#\" ",
            "xmlns:cim=\""
        ));
        xml.push_str(&first.namespace);
        xml.push_str("\">\n");
        for section in sections {
            section.write_body(&mut xml);
        }
        xml.push_str("</rdf:RDF>\n");
        MemoryArtifact::new(first.name.clone(), xml.into_bytes())
    }

    fn write_body(&self, xml: &mut String) {
        let mut close = "";
        for (i, row) in self.rows.iter().enumerate() {
            let tag = &self.tags[row.tag as usize];
            let object = matches!(tag.kind, Kind::Definition | Kind::About);
            if object {
                xml.push_str(close);
                close = &tag.close;
            }
            xml.push_str(&tag.open);
            if self.escaped && tag.kind != Kind::Text {
                xml.push_str(&Attribute::from((tag.name.as_str(), self.value(i))).value);
            } else if self.escaped && self.value(i).contains(['&', '<', '>', '\r']) {
                xml.push_str(
                    &quick_xml::escape::partial_escape(self.value(i)).replace('\r', "&#13;"),
                );
            } else {
                xml.push_str(self.value(i));
            }
            xml.push_str(if object { "\">\n" } else { &tag.close });
        }
        xml.push_str(close);
    }
}

// Seek an identity attribute after the boundary and split immediately
// before the object containing it. A candidate inside a literal will fail
// the complete-object check on the slice, never silently truncate a value.
fn chunks(mut body: &str) -> Vec<&str> {
    const CHUNK: usize = 1024 * 1024;
    let mut parts = Vec::new();
    while body.len() > CHUNK {
        let start = memchr::memmem::find_iter(&body.as_bytes()[CHUNK..], b" rdf:")
            .map(|pos| pos + CHUNK)
            .find_map(|at| {
                let attr = &body[at..];
                if !attr.starts_with(" rdf:ID=") && !attr.starts_with(" rdf:about=") {
                    return None;
                }
                let open = body[..at].rfind(['<', '>'])?;
                (open > 0 && body.as_bytes()[open] == b'<').then_some(open)
            });
        let Some(start) = start else { break };
        parts.push(&body[..start]);
        body = &body[start..];
    }
    parts.push(body);
    parts
}

type Job<'a> = (&'a ArtifactPath, &'a flat::Namespaces, &'a str);

// Batch in input order and bound both passes to the same number of workers.
fn parallel<T: Send, R: Send>(
    items: &mut [T],
    workers: usize,
    f: impl Fn(usize, &mut T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    let run = |start, batch: &mut [T]| {
        (start..)
            .zip(batch)
            .map(|(i, item)| f(i, item))
            .collect::<Result<Vec<_>>>()
    };
    if workers == 1 {
        return run(0, items);
    }
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let size = items.len().div_ceil(workers);
        for (i, batch) in items.chunks_mut(size).enumerate() {
            handles.push(
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || run(i * size, batch))
                    .map_err(|e| format_error(format!("cannot start CIM XML worker: {e}")))?,
            );
        }
        let mut result = Vec::new();
        for h in handles {
            result.extend(
                h.join()
                    .map_err(|_| format_error("CIM XML worker failed"))??,
            );
        }
        Ok(result)
    })
}

#[derive(Default)]
struct Index {
    subjects: usize,
    classes: HashMap<String, Vec<usize>>,
}

impl Index {
    fn build(parts: &mut [Part], sections: &[Section]) -> Result<Self> {
        // A stable sort keeps values in file order within each subject.
        parts.sort_by(|a, b| {
            a.hash
                .cmp(&b.hash)
                .then_with(|| a.id(sections).cmp(b.id(sections)))
        });
        let mut index = Self::default();
        let mut start = 0;
        for group in parts.chunk_by(|a, b| a.hash == b.hash && a.id(sections) == b.id(sections)) {
            let mut defined = false;
            let mut header = None;
            for part in group {
                let section = &sections[part.section];
                let tag = &section.tags[section.rows[part.start as usize].tag as usize];
                let is_header = tag.name == "md:FullModel";
                if header
                    .replace(is_header)
                    .is_some_and(|was| was != is_header)
                {
                    return Err(format_error(format!(
                        "model header and object share the normalized identifier {}",
                        part.id(sections)
                    )));
                }
                if tag.kind == Kind::Definition && std::mem::replace(&mut defined, true) {
                    return Err(format_error(format!(
                        "duplicate CIM definition for {}",
                        part.id(sections)
                    )));
                }
                if let Some(class) = index.classes.get_mut(&tag.name) {
                    if class.last() != Some(&start) {
                        class.push(start);
                    }
                } else {
                    index.classes.insert(tag.name.clone(), vec![start]);
                }
            }
            start += group.len();
            index.subjects += 1;
        }
        Ok(index)
    }
}

impl CimProfiles {
    /// Read the XML files in a directory. This accepts flat UTF-8 CIM16
    /// and CIM100 documents with standard prefixes and one RDF attribute
    /// per object or reference. Unsupported shapes are rejected.
    pub fn read(source: Source) -> Result<Self> {
        let mut files = Vec::new();
        for name in source.entry_names().map_err(|e| source_error(&e))? {
            match extension(name.as_str()) {
                Some("xml") => {}
                Some("zip") => {
                    return Err(format_error("unpack ZIP files before reading CIM profiles"));
                }
                _ => continue,
            }
            let buffer = source.buffer(&name).map_err(|e| source_error(&e))?;
            files.push((name, buffer));
        }
        drop(source);
        let mut roots = Vec::new();
        for (name, buffer) in &files {
            let xml = std::str::from_utf8(buffer.content_bytes())
                .map_err(|e| format_error(format!("{name} is not UTF-8 XML: {e}")))?;
            let (ns, body) = flat::Namespaces::root(xml)
                .ok_or_else(|| format_error(format!("expected flat CIM XML in {name}")))?;
            roots.push((name, ns, body));
        }
        let mut jobs = Vec::new();
        for (name, ns, body) in &roots {
            jobs.extend(chunks(body).into_iter().map(|part| (*name, ns, part)));
        }
        if jobs.is_empty() {
            return Err(format_error("no CIM XML profiles"));
        }
        let workers = if cfg!(target_family = "wasm") {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(8)
                .min(jobs.len())
        };
        let hash = RandomState::new();
        let parsed = parallel(&mut jobs, workers, |i, job| Section::read(i, &hash, *job))?;
        // Only the decoded values and vocabulary are needed for the join.
        drop(files);
        let total = parsed.iter().map(|(_, parts)| parts.len()).sum::<usize>();
        let mut buckets = (0..workers)
            .map(|_| Vec::with_capacity(total / workers + total / 100))
            .collect::<Vec<_>>();
        let mut sections: Vec<Section> = Vec::with_capacity(parsed.len());
        for (section, rows) in parsed {
            if sections
                .first()
                .is_some_and(|first| first.namespace != section.namespace)
            {
                return Err(format_error("mixed CIM XML namespaces"));
            }
            sections.push(section);
            for part in rows {
                buckets[part.hash as usize % workers].push(part);
            }
        }
        let indexes = parallel(&mut buckets, workers, |_, parts| {
            Index::build(parts, &sections)
        })?;
        let mut subjects = 0;
        let mut classes: HashMap<String, Vec<usize>> = HashMap::new();
        let mut parts = Vec::with_capacity(total);
        let mut offsets = Vec::new();
        for (bucket, index) in buckets.into_iter().zip(indexes) {
            offsets.push(parts.len());
            subjects += index.subjects;
            for (name, positions) in index.classes {
                classes
                    .entry(name)
                    .or_default()
                    .extend(positions.into_iter().map(|i| i + parts.len()));
            }
            parts.extend(bucket);
        }
        offsets.push(parts.len());
        if parts.is_empty() {
            return Err(format_error("no CIM XML subjects"));
        }
        Ok(Self {
            sections,
            hash,
            parts,
            classes,
            subjects,
            offsets,
        })
    }

    /// Number of distinct subjects, including model headers.
    pub fn len(&self) -> usize {
        self.subjects
    }

    /// Whether this dataset has no subjects.
    pub fn is_empty(&self) -> bool {
        self.subjects == 0
    }

    /// Number of distinct subjects described with this exact class.
    pub fn count_type(&self, class: &str) -> usize {
        self.classes.get(class).map_or(0, Vec::len)
    }

    /// Normalized IDs in first appearance order for one exact class.
    pub fn ids(&self, class: &str) -> Vec<&str> {
        let mut positions = self.classes.get(class).cloned().unwrap_or_default();
        positions.sort_unstable_by_key(|&i| (self.parts[i].section, self.parts[i].start));
        positions
            .into_iter()
            .map(|i| self.parts[i].id(&self.sections))
            .collect()
    }

    /// Distinct subjects with the named property, including subclasses.
    pub fn count_property(&self, property: &str) -> usize {
        self.parts
            .chunk_by(|a, b| a.hash == b.hash && a.id(&self.sections) == b.id(&self.sections))
            .filter(|group| {
                group.iter().any(|part| {
                    let doc = &self.sections[part.section];
                    part.rows()
                        .any(|i| doc.tags[doc.rows[i].tag as usize].name == property)
                })
            })
            .count()
    }

    /// Literal or resource values, in document order, across all profiles.
    pub fn values(&self, id: &str, property: &str) -> Vec<&str> {
        let key = self.hash.hash_one(id);
        let bucket = key as usize % (self.offsets.len() - 1);
        let parts = &self.parts[self.offsets[bucket]..self.offsets[bucket + 1]];
        let start = parts.partition_point(|p| p.hash < key);
        let mut out = Vec::new();
        for part in parts[start..].iter().take_while(|p| p.hash == key) {
            if part.id(&self.sections) != id {
                continue;
            }
            let doc = &self.sections[part.section];
            for i in part.rows() {
                if doc.tags[doc.rows[i].tag as usize].name == property {
                    out.push(doc.value(i));
                }
            }
        }
        out
    }

    /// Serialize each profile's statements as fresh XML, preserving their
    /// original identifiers, file names, version and profile membership.
    pub fn emit(
        &self,
        destination: Destination,
    ) -> std::result::Result<EmitResult, powerio_core::Error> {
        let artifacts = self
            .sections
            .chunk_by(|a, b| a.name == b.name)
            .map(Section::encode)
            .collect();
        destination.__commit_artifacts(true, Fidelity::Canonical, artifacts, Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_split_between_objects_and_preserve_literal_identity_markers() {
        let large = "é".repeat(530_000);
        let body = format!(
            r##"<cim:Terminal rdf:ID="_a"><cim:IdentifiedObject.name>{large} rdf:ID="ignore"</cim:IdentifiedObject.name></cim:Terminal><cim:Terminal rdf:about="#_a"/>"##
        );
        let slices = chunks(&body);
        assert_eq!(slices.len(), 2);
        assert!(slices[1].starts_with("<cim:Terminal "));
        assert_eq!(slices.concat(), body);
    }

    #[test]
    fn equal_sort_keys_do_not_join_different_identifiers() {
        let xml = r##"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
                              xmlns:cim="http://iec.ch/TC57/CIM100#">
           <cim:Terminal rdf:ID="_b"/><cim:Terminal rdf:ID="_a"/>
           <cim:Terminal rdf:about="#_b"/>
        </rdf:RDF>"##;
        let (ns, body) = flat::Namespaces::root(xml).unwrap();
        let file = ArtifactPath::new("eq.xml").unwrap();
        let (section, mut parts) =
            Section::read(0, &RandomState::new(), (&file, &ns, body)).unwrap();
        for part in &mut parts {
            part.hash = 0;
        }
        let index = Index::build(&mut parts, &[section]).unwrap();
        assert_eq!(index.subjects, 2);
        assert_eq!(index.classes["Terminal"].len(), 2);
    }
}
