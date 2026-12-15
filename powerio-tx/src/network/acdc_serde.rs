//! A network containing AC/DC equipment uses a mandatory nested type tag.
//! Ordinary networks keep their original record shape.

use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{BalancedNetwork, BalancedNetworkTables};
use crate::acdc::BalancedAcDcEquipment;

const TYPE: &str = "powerio.BalancedAcDcNetwork";

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
enum AcDcNetworkTag {
    #[serde(rename = "powerio.BalancedAcDcNetwork")]
    AcDc,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct AcDcNetworkWire {
    #[serde(rename = "type")]
    _tag: AcDcNetworkTag,
    value: AcDcNetworkFields,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct AcDcNetworkFields {
    #[serde(with = "BalancedNetworkTables")]
    #[cfg_attr(feature = "schema", schemars(with = "NetworkBodySchema"))]
    network: BalancedNetworkTables,
    equipment: BalancedAcDcEquipment,
}

pub(super) fn untagged_equipment<'de, D: Deserializer<'de>>(
    _: D,
) -> Result<Option<std::sync::Arc<BalancedAcDcEquipment>>, D::Error> {
    Err(serde::de::Error::custom(
        "AC/DC equipment requires a powerio.BalancedAcDcNetwork record",
    ))
}

struct Body<'a>(&'a BalancedNetworkTables);
impl Serialize for Body<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        BalancedNetworkTables::serialize(self.0, serializer)
    }
}

struct AcDcBody<'a>(&'a BalancedNetworkTables, &'a BalancedAcDcEquipment);
impl Serialize for AcDcBody<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut body = serializer.serialize_struct("AcDcNetworkFields", 2)?;
        body.serialize_field("network", &Body(self.0))?;
        body.serialize_field("equipment", self.1)?;
        body.end()
    }
}

pub(super) fn serialize<S: Serializer>(
    net: &BalancedNetwork,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let serializer = powerio_core::__implementation::nonfinite::NonFiniteSer(serializer);
    let Some(equipment) = net.ac_dc_equivalent() else {
        return Body(&net.tables).serialize(serializer);
    };
    equipment.validate(net).map_err(serde::ser::Error::custom)?;
    let mut wrapper = serializer.serialize_struct("AcDcNetworkWire", 2)?;
    wrapper.serialize_field("type", TYPE)?;
    wrapper.serialize_field("value", &AcDcBody(&net.tables, equipment))?;
    wrapper.end()
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BalancedNetwork, D::Error> {
    struct NetworkVisitor;
    impl<'de> Visitor<'de> for NetworkVisitor {
        type Value = BalancedNetwork;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a balanced network or a tagged AC/DC network")
        }

        fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
            let (extended, d) = powerio_core::__implementation::tagged_record(
                map,
                "ac_dc_equivalent",
                "AC/DC equipment requires a powerio.BalancedAcDcNetwork record",
            )?;
            if extended {
                let wrapper = AcDcNetworkWire::deserialize(d)?;
                let mut network = BalancedNetwork::from_tables(wrapper.value.network);
                network
                    .set_ac_dc_equivalent(Some(wrapper.value.equipment))
                    .map_err(serde::de::Error::custom)?;
                return Ok(network);
            }
            let network = BalancedNetwork::from_tables(BalancedNetworkTables::deserialize(d)?);
            Ok(network)
        }
    }
    powerio_core::__implementation::nonfinite::NonFiniteDe(d).deserialize_map(NetworkVisitor)
}

#[cfg(feature = "schema")]
struct NetworkBodySchema;

#[cfg(feature = "schema")]
impl schemars::JsonSchema for NetworkBodySchema {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "BalancedNetworkBody".into()
    }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        BalancedNetworkTables::json_schema(generator)
    }
}

#[cfg(feature = "schema")]
pub(super) fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    use schemars::JsonSchema;
    schemars::json_schema!({"anyOf": [
        BalancedNetworkTables::json_schema(generator),
        generator.subschema_for::<AcDcNetworkWire>(),
    ]})
}
