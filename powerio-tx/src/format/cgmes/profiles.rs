//! Read-only, profile-preserving CIM data before electrical conversion.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};

use powerio_core::{ArtifactPath, Destination, EmitResult, Fidelity, Source};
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
        let mut parts: Vec<Part> = Vec::with_capacity(xml.len() / 400);
        let mut tags = Vec::new();
        let mut dictionary = HashMap::new();
        let mut rows = Vec::with_capacity(xml.len() / 64);
        let mut values = String::with_capacity(xml.len() / 4);
        let mut known = [("", Kind::Text, 0); 256];
        // Only character references can introduce a literal CR, quote or
        // markup character that needs escaping again on output.
        let escaped = memchr::memchr(b'&', xml.as_bytes()).is_some();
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
            let normalize = escaped
                || if kind == Kind::Text {
                    value.contains('\r')
                } else {
                    memchr::memchr3(b'\t', b'\r', b'\n', value.as_bytes()).is_some()
                };
            if !normalize {
                values.push_str(value);
            } else if kind == Kind::Text {
                invalid |= !append_literal(&mut values, value);
            } else {
                invalid |= !append_attribute(&mut values, qname, value);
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

    fn encode(sections: &[Self]) -> Vec<u8> {
        let mut xml = String::with_capacity(
            sections
                .iter()
                .map(|s| s.values.len() + 68 * s.rows.len())
                .sum(),
        );
        for (i, section) in sections.iter().enumerate() {
            section.append(&mut xml, i, sections.len());
        }
        xml.into_bytes()
    }

    fn stream(sections: &[Self], output: &mut dyn Write) -> io::Result<()> {
        // For large profiles, overlap encoding the next section with writing
        // the current one. Small files already run in parallel across profiles.
        if sections.len() >= 16
            && !cfg!(target_family = "wasm")
            && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1)
        {
            return Self::pipeline(sections, output);
        }
        let first = &sections[0];
        let mut xml = String::with_capacity(CHUNK.min(first.values.len() + 68 * first.rows.len()));
        for (i, section) in sections.iter().enumerate() {
            section.append(&mut xml, i, sections.len());
            output.write_all(xml.as_bytes())?;
            xml.clear();
        }
        Ok(())
    }

    fn pipeline(sections: &[Self], output: &mut dyn Write) -> io::Result<()> {
        std::thread::scope(|scope| {
            // A rendezvous leaves at most one buffer on each side. Return
            // each written buffer before taking the next one. Dropping the
            // receiver on an I/O error also releases a blocked encoder.
            let (send, ready) = std::sync::mpsc::sync_channel(0);
            let (recycle, spare) = std::sync::mpsc::channel::<String>();
            let encoder = std::thread::Builder::new().spawn_scoped(scope, move || {
                for (i, section) in sections.iter().enumerate() {
                    let mut xml = spare
                        .try_recv()
                        .unwrap_or_else(|_| String::with_capacity(CHUNK));
                    xml.clear();
                    section.append(&mut xml, i, sections.len());
                    if send.send(xml).is_err() {
                        break;
                    }
                }
            })?;
            for xml in ready {
                output.write_all(xml.as_bytes())?;
                let _ = recycle.send(xml);
            }
            encoder
                .join()
                .map_err(|_| io::Error::other("CIM XML encoder failed"))
        })
    }

    fn append(&self, xml: &mut String, index: usize, count: usize) {
        if index == 0 {
            xml.push_str(concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" ",
                "xmlns:md=\"http://iec.ch/TC57/61970-552/ModelDescription/1#\" ",
                "xmlns:eu=\"http://iec.ch/TC57/CIM100-European#\" ",
                "xmlns:entsoe=\"http://entsoe.eu/CIM/SchemaExtension/3/1#\" ",
                "xmlns:cim=\""
            ));
            xml.push_str(&self.namespace);
            xml.push_str("\">\n");
        }
        self.write_body(xml);
        if index + 1 == count {
            xml.push_str("</rdf:RDF>\n");
        }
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

// Keep complete objects together. Inside a value, a marker follows a
// quote or '>', never '<'. The parser still checks every tag and attribute.
fn boundary(bytes: &[u8]) -> Option<usize> {
    let half = bytes.len() / 2;
    let mut tail = &bytes[half..];
    while let Some(at) = memchr::memmem::rfind(tail, b"rdf:") {
        let attr = &tail[at..];
        if attr.starts_with(b"rdf:ID") || attr.starts_with(b"rdf:about") {
            let open = memchr::memrchr3(b'<', b'>', b'"', &tail[..at])?;
            if tail[open] == b'<' {
                return Some(half + open);
            }
            // Skip the value, even if it contains many markers.
            tail = &tail[..open];
        } else {
            tail = &tail[..at];
        }
    }
    None
}

const CHUNK: usize = 512 * 1024;
type Parsed = (Section, Vec<Part>);
type Job<'a> = (&'a ArtifactPath, &'a flat::Namespaces, &'a str);

struct Chunk {
    name: ArtifactPath,
    ns: flat::Namespaces,
    bytes: Vec<u8>,
    start: usize,
    last: bool,
}

impl Chunk {
    fn parse(&self, index: usize, hash: &RandomState) -> Result<Parsed> {
        let name = &self.name;
        let mut body = utf8(name, &self.bytes[self.start..])?;
        if self.last {
            body = flat::Namespaces::end(body)
                .ok_or_else(|| format_error(format!("expected flat CIM XML in {name}")))?;
        }
        Section::read(index, hash, (name, &self.ns, body))
    }
}

fn utf8<'a>(name: &ArtifactPath, bytes: &'a [u8]) -> Result<&'a str> {
    std::str::from_utf8(bytes).map_err(|e| format_error(format!("{name} is not UTF-8 XML: {e}")))
}

// Return a spare buffer from the previous submission. An oversized object
// grows only its own chunk, and an incomplete final UTF-8 sequence stays
// with the next object until the entire section can be checked.
fn stream(
    source: Source,
    names: &[ArtifactPath],
    mut submit: impl FnMut(Chunk) -> Result<Vec<u8>>,
) -> Result<()> {
    let mut bytes = Vec::new();
    source.__visit_entries(names, source_error, |name, reader, mut remaining| {
        if remaining > u32::MAX as usize {
            return Err(format_error(
                "a CIM XML profile exceeds the 32-bit offset range",
            ));
        }
        let mut ns = None;
        loop {
            let len = bytes.len();
            let target = CHUNK.max(len.saturating_mul(2));
            let n = (target - len).min(remaining);
            bytes
                .try_reserve_exact(n)
                .map_err(|_| format_error(format!("cannot reserve XML buffer for {name}")))?;
            bytes.resize(len + n, 0);
            reader
                .read_exact(&mut bytes[len..])
                .map_err(|e| format_error(format!("cannot read {name}: {e}")))?;
            remaining -= n;
            let last = remaining == 0;
            let tail = if last {
                Vec::new()
            } else if let Some(at) = boundary(&bytes) {
                bytes.split_off(at)
            } else {
                continue;
            };
            let (root, start) = if let Some(root) = &ns {
                (root, 0)
            } else {
                let xml = utf8(name, &bytes)?;
                let (root, body) =
                    flat::Namespaces::start(xml.strip_prefix('\u{feff}').unwrap_or(xml))
                        .ok_or_else(|| format_error(format!("expected flat CIM XML in {name}")))?;
                (&*ns.insert(root), xml.len() - body.len())
            };
            bytes = submit(Chunk {
                name: name.clone(),
                ns: root.clone(),
                bytes: std::mem::take(&mut bytes),
                start,
                last,
            })?;
            if bytes.capacity() > CHUNK {
                bytes = Vec::new();
            }
            bytes.clear();
            if last {
                return Ok(());
            }
            bytes.extend_from_slice(&tail);
        }
    })
}

// At most one chunk per worker plus the one being filled. Collect by
// input position, even when the workers finish out of order.
fn decode(
    source: Source,
    names: &[ArtifactPath],
    hash: &RandomState,
    workers: usize,
) -> Result<Vec<Parsed>> {
    let mut parsed = Vec::new();
    if workers == 1 {
        stream(source, names, |chunk| {
            parsed.push(chunk.parse(parsed.len(), hash)?);
            Ok(chunk.bytes)
        })?;
        return Ok(parsed);
    }
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut senders = Vec::new();
        for worker in 0..workers {
            let (send, receive) = std::sync::mpsc::sync_channel::<(usize, Chunk)>(1);
            senders.push(send);
            let tx = tx.clone();
            std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    while let Ok((index, chunk)) = receive.recv() {
                        let result = chunk.parse(index, hash);
                        if tx.send((worker, index, chunk.bytes, result)).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| format_error(format!("cannot start CIM XML worker: {e}")))?;
        }
        drop(tx);
        let mut results = Vec::new();
        let mut received = || -> Result<(usize, Vec<u8>)> {
            let (worker, index, bytes, result) = rx
                .recv()
                .map_err(|_| format_error("CIM XML worker failed"))?;
            results.push((index, result?));
            Ok((worker, bytes))
        };
        let mut sent = 0;
        stream(source, names, |chunk| {
            let (worker, spare) = if sent < workers {
                (sent, Vec::new())
            } else {
                received()?
            };
            senders[worker]
                .send((sent, chunk))
                .map_err(|_| format_error("CIM XML worker failed"))?;
            sent += 1;
            Ok(spare)
        })?;
        drop(senders);
        for _ in 0..sent.min(workers) {
            received()?;
        }
        results.sort_unstable_by_key(|(index, _)| *index);
        parsed.extend(results.into_iter().map(|(_, data)| data));
        Ok(parsed)
    })
}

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
        // Break ties in document order without allocating sort scratch space.
        parts.sort_unstable_by(|a, b| {
            a.hash
                .cmp(&b.hash)
                .then_with(|| a.id(sections).cmp(b.id(sections)))
                .then_with(|| (a.section, a.start).cmp(&(b.section, b.start)))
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
            files.push(name);
        }
        if files.is_empty() {
            return Err(format_error("no CIM XML profiles"));
        }
        let workers = if cfg!(target_family = "wasm") {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(8)
        };
        let hash = RandomState::new();
        let parsed = decode(source, &files, &hash, workers)?;
        let workers = workers.min(parsed.len());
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
            .map(|sections| (sections[0].name.clone(), sections))
            .collect();
        destination.__write_directory(
            Fidelity::Canonical,
            artifacts,
            |sections| Section::encode(sections),
            |sections, output| Section::stream(sections, output),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn sections_split_between_objects_and_preserve_literal_identity_markers() {
        let large = "é".repeat(530_000);
        let body = format!(
            r##"<cim:Terminal rdf:ID="_a"><cim:IdentifiedObject.name>{large} rdf:ID="ignore"</cim:IdentifiedObject.name></cim:Terminal><cim:Terminal rdf:about="#_a"><cim:Terminal.ConductingEquipment rdf:resource="#rdf:ID"/></cim:Terminal>"##
        );
        let at = boundary(body.as_bytes()).unwrap();
        let slices = [&body[..at], &body[at..]];
        assert!(slices[1].starts_with("<cim:Terminal "));
        assert_eq!(slices.concat(), body);
    }

    fn in_memory(xml: &str) -> Source {
        Source::from_memory_tree(
            "profiles",
            [(
                ArtifactPath::new("eq.xml").unwrap(),
                std::sync::Arc::from(xml.as_bytes()),
            )],
            None,
        )
        .unwrap()
    }

    #[test]
    fn streamed_sections_keep_order_and_decode_across_buffer_boundaries() {
        let mut xml = String::from(
            "\u{feff}<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:cim=\"http://iec.ch/TC57/CIM100#\">",
        );
        let mut expected = Vec::new();
        for i in 0..40 {
            let literal = format!("{i} {}", "中".repeat(14_000));
            write!(xml,
                "<cim:Terminal\n rdf:about = \"#_same\"><cim:IdentifiedObject.name>{literal}</cim:IdentifiedObject.name></cim:Terminal>"
            ).unwrap();
            expected.push(literal);
        }
        // A single object may be larger than an ordinary buffer.
        let large = "é".repeat(CHUNK);
        write!(xml,
            "<cim:Terminal rdf:ID=\"_same\"><cim:IdentifiedObject.name>{large}</cim:IdentifiedObject.name></cim:Terminal></rdf:RDF>"
        ).unwrap();
        expected.push(large);
        let source = in_memory(&xml);
        let names = source.entry_names().unwrap();
        let serial = decode(source.clone(), &names, &RandomState::new(), 1).unwrap();
        assert!(serial.len() > 2);
        let profiles = CimProfiles::read(source).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles.values("same", "IdentifiedObject.name"), expected);
        assert_eq!(profiles.ids("Terminal"), ["same"]);
        assert_eq!(profiles.count_property("IdentifiedObject.name"), 1);

        let truncated = xml.strip_suffix("</rdf:RDF>").unwrap();
        assert!(CimProfiles::read(in_memory(truncated)).is_err());
    }

    #[test]
    fn disk_and_memory_profiles_have_identical_order_and_escaping() {
        let mut xml = String::from(
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:cim=\"http://iec.ch/TC57/CIM100#\">",
        );
        let text = "中".repeat(10_000);
        for i in 0..32 {
            write!(xml, "<cim:Terminal rdf:ID=\"_{i}\"><cim:IdentifiedObject.name>{text}&amp;&#13;{i}</cim:IdentifiedObject.name></cim:Terminal>").unwrap();
        }
        xml.push_str("</rdf:RDF>");
        let profiles = CimProfiles::read(in_memory(&xml)).unwrap();
        assert!(profiles.sections.len() > 1);
        let memory = profiles.emit(Destination::memory("data").unwrap()).unwrap();
        let powerio_core::EmittedOutput::Memory { artifacts } = memory.output() else {
            panic!("memory output expected")
        };
        let expected = artifacts[0].bytes();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("profiles");
        profiles.emit(Destination::path(&path)).unwrap();
        assert_eq!(std::fs::read(path.join("eq.xml")).unwrap(), expected);
        assert!(profiles.emit(Destination::path(&path)).is_err());

        // Exercise the concurrent encoder even on a single-core test runner.
        let mut written = Vec::new();
        Section::pipeline(&profiles.sections, &mut written).unwrap();
        assert_eq!(written, expected);
        let mut short = &mut [0_u8; 8][..];
        let error = Section::pipeline(&profiles.sections, &mut short).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
    }

    #[test]
    fn unescaped_crlf_documents_normalize_text_and_attributes() {
        let xml = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:cim=\"http://iec.ch/TC57/CIM100#\">\r\n\
            <cim:Terminal rdf:ID=\"_a\tb\"><cim:IdentifiedObject.name>A\r\nB\rC</cim:IdentifiedObject.name></cim:Terminal></rdf:RDF>";
        let profiles = CimProfiles::read(in_memory(xml)).unwrap();
        assert_eq!(profiles.values("a b", "IdentifiedObject.name"), ["A\nB\nC"]);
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
