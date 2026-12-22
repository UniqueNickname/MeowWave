//! Optional measured attributes for recommendation rules. No external catalog is consulted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioFeatures {
    pub energy: Option<f64>,
    pub instrumentalness: Option<f64>,
}
