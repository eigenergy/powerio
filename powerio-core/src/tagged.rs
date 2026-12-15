//! Streaming selection between a legacy record and a mandatory tagged extension.
use serde::de::{DeserializeSeed, IntoDeserializer, MapAccess, value::MapAccessDeserializer};

/// Peek at one key and replay it to the selected decoder. Reserved fields on
/// a legacy body are errors even when they appear after ordinary fields.
pub fn tagged_record<'de, M: MapAccess<'de>>(
    mut map: M,
    extension: &'static str,
    error: &'static str,
) -> Result<(bool, MapAccessDeserializer<FirstKey<M>>), M::Error> {
    let first = map.next_key::<String>()?;
    let tagged = first
        .as_deref()
        .is_some_and(|k| matches!(k, "type" | "value"));
    let replay = FirstKey {
        first,
        map,
        legacy: !tagged,
        extension,
        error,
    };
    Ok((tagged, MapAccessDeserializer::new(replay)))
}

pub struct FirstKey<M> {
    first: Option<String>,
    map: M,
    legacy: bool,
    extension: &'static str,
    error: &'static str,
}

impl<'de, M: MapAccess<'de>> MapAccess<'de> for FirstKey<M> {
    type Error = M::Error;
    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let key = match self.first.take() {
            Some(first) => Some(first),
            None => self.map.next_key::<String>()?,
        };
        key.map(|key| {
            if self.legacy && (matches!(key.as_str(), "type" | "value") || key == self.extension) {
                return Err(serde::de::Error::custom(self.error));
            }
            seed.deserialize(key.into_deserializer())
        })
        .transpose()
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        self.map.next_value_seed(seed)
    }
    fn size_hint(&self) -> Option<usize> {
        self.map
            .size_hint()
            .map(|n| n.saturating_add(usize::from(self.first.is_some())))
    }
}
