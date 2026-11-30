use crate::SCHEMA_VERSION;
use serde::{Deserialize, Deserializer, Serialize, de};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
};
use thiserror::Error;

use crate::model::Model;

#[derive(Debug, Serialize, Deserialize)]
pub struct Solution {
    pub schema_version: u32,
    #[serde(flatten)]
    pub values: SolutionValues,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "snake_case", deny_unknown_fields)]
pub enum SolutionValues {
    Dense {
        values: Vec<f64>,
    },
    NamedSparse {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_value: Option<f64>,
        #[serde(deserialize_with = "unique_names")]
        values: BTreeMap<Box<str>, f64>,
    },
}

impl Solution {
    pub fn dense(values: Vec<f64>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            values: SolutionValues::Dense { values },
        }
    }

    pub fn into_original_order(self, model: &Model) -> Result<Vec<f64>, SolutionError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(SolutionError::SchemaVersion {
                version: self.schema_version,
            });
        }
        match self.values {
            SolutionValues::Dense { values } if values.len() == model.columns.len() => Ok(values),
            SolutionValues::Dense { values } => Err(SolutionError::Length {
                expected: model.columns.len(),
                received: values.len(),
            }),
            SolutionValues::NamedSparse {
                default_value,
                values,
            } => {
                if default_value.is_some_and(|default| default != 0.0) {
                    return Err(SolutionError::DefaultValue);
                }
                let indices: HashMap<_, _> = model
                    .columns
                    .iter()
                    .enumerate()
                    .map(|(i, col)| (&*col.name, i))
                    .collect();
                let mut dense = vec![None; indices.len()];
                for (name, value) in values {
                    let index = indices
                        .get(name.as_ref())
                        .ok_or_else(|| SolutionError::UnknownVariable { name: name.clone() })?;
                    dense[*index] = Some(value);
                }
                dense
                    .into_iter()
                    .enumerate()
                    .map(|(i, value)| {
                        value
                            .or(default_value)
                            .ok_or_else(|| SolutionError::MissingVariable {
                                name: model.columns[i].name.clone(),
                            })
                    })
                    .collect()
            }
        }
    }
}

#[derive(Clone, Debug, Error, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum SolutionError {
    #[error("unsupported solution schema version {version}")]
    SchemaVersion { version: u32 },
    #[error("expected {expected} values, received {received}")]
    Length { expected: usize, received: usize },
    #[error("unknown variable {name:?}")]
    UnknownVariable { name: Box<str> },
    #[error("missing variable {name:?}")]
    MissingVariable { name: Box<str> },
    #[error("the only supported sparse default value is zero")]
    DefaultValue,
}

fn unique_names<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<Box<str>, f64>, D::Error> {
    struct UniqueNames;

    impl<'de> de::Visitor<'de> for UniqueNames {
        type Value = BTreeMap<Box<str>, f64>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a mapping of distinct original variable names to values")
        }

        fn visit_map<A: de::MapAccess<'de>>(self, mut values: A) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some((name, value)) = values.next_entry::<Box<str>, f64>()? {
                if result.insert(name.clone(), value).is_some() {
                    return Err(de::Error::custom(format!("duplicate variable {name:?}")));
                }
            }
            Ok(result)
        }
    }

    deserializer.deserialize_map(UniqueNames)
}
