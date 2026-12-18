use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Finite(f64);

#[derive(Clone, Copy, Debug, Error)]
#[error("expected a finite number")]
pub struct NonFinite;

impl Finite {
    pub const ZERO: Self = Self(0.0);

    pub fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Finite {
    type Error = NonFinite;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        value.is_finite().then_some(Self(value)).ok_or(NonFinite)
    }
}

impl From<Finite> for f64 {
    fn from(value: Finite) -> Self {
        value.get()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectiveSense {
    #[default]
    Minimize,
    Maximize,
}

impl ObjectiveSense {
    /// Converts between original objective units and the internal minimization units.
    pub fn normalize(self, value: f64) -> f64 {
        match self {
            Self::Minimize => value,
            Self::Maximize => -value,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Bound {
    #[default]
    Unknown,
    Finite(Finite),
}

impl From<Option<Finite>> for Bound {
    fn from(value: Option<Finite>) -> Self {
        value.map_or(Self::Unknown, Self::Finite)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Gap {
    #[default]
    Unknown,
    Finite(Finite),
    Infinite,
}

impl Gap {
    pub(crate) fn within(self, tolerance: Finite) -> bool {
        self.finite().is_some_and(|gap| gap <= tolerance)
    }

    pub fn finite(self) -> Option<Finite> {
        match self {
            Self::Finite(value) => Some(value),
            _ => None,
        }
    }
}

/// The bounds are expressed in normalized minimization units.
pub fn relative_gap(primal: Bound, dual: Bound) -> Gap {
    let (Bound::Finite(primal), Bound::Finite(dual)) = (primal, dual) else {
        return Gap::Unknown;
    };
    let (primal, dual) = (primal.get(), dual.get());
    if dual > primal {
        return Gap::Unknown;
    }
    if primal == dual {
        return Gap::Finite(Finite::ZERO);
    }
    if primal == 0.0 {
        return Gap::Infinite;
    }
    let width = primal - dual;
    let gap = if width.is_finite() {
        width / primal.abs()
    } else {
        primal / primal.abs() - dual / primal.abs()
    };
    Finite::try_from(gap).map_or(Gap::Infinite, Gap::Finite)
}
