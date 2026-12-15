//! Projected coordinate systems: converting map coordinates to longitude and
//! latitude for plotting.
//!
//! Network files often carry projected coordinates (UTM, a national grid)
//! without naming the projection, and a map needs longitude and latitude.
//! [`Crs::from_code`] knows the projections most networks use, by EPSG code:
//!
//! * transverse Mercator: UTM on WGS 84 (`EPSG:326zz`, `327zz`), ETRS89
//!   (`258zz`) and NAD83 (`269zz`); MGA on GDA94 (`283zz`) and GDA2020
//!   (`78zz`); NZTM2000 (`2193`); SWEREF99 TM (`3006`);
//! * Web Mercator (`3857`);
//! * longitude and latitude themselves (`4326`, `4283`, `7844`, `4258`,
//!   `4269`, `4167`, `4619`).
//!
//! Transverse Mercator uses Krüger's series to sixth order in the third
//! flattening (Karney, *Transverse Mercator with an accuracy of a few
//! nanometers*, J. Geodesy 85, 2011), accurate to well under a millimetre
//! within the zones these grids cover. Longitude and latitude are returned
//! on the coordinate system's own datum: no datum shift is applied, so a
//! GDA2020, ETRS89, or NAD83 point lands within a couple of metres of its
//! WGS 84 position, which a map does not resolve. Grids on older datums
//! (OSGB36, NAD27, ED50) are left out because their shifts are tens to
//! hundreds of metres.

use std::f64::consts::PI;

/// A reference ellipsoid: semi-major axis (m) and flattening.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipsoid {
    pub a: f64,
    pub f: f64,
}

impl Ellipsoid {
    pub const WGS84: Ellipsoid = Ellipsoid {
        a: 6_378_137.0,
        f: 1.0 / 298.257_223_563,
    };
    pub const GRS80: Ellipsoid = Ellipsoid {
        a: 6_378_137.0,
        f: 1.0 / 298.257_222_101,
    };
}

/// How a coordinate system maps longitude and latitude to the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Projection {
    /// Longitude (X) and latitude (Y) in degrees: no projection.
    Geographic,
    /// Transverse Mercator, angles in degrees, offsets in metres.
    TransverseMercator {
        ellipsoid: Ellipsoid,
        lon0: f64,
        lat0: f64,
        k0: f64,
        false_easting: f64,
        false_northing: f64,
    },
    /// Web Mercator (spherical, on WGS 84's semi-major axis).
    WebMercator,
}

/// A coordinate system known by its EPSG code, built by [`Crs::from_code`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Crs {
    /// `EPSG:<code>`.
    pub code: String,
    /// A short human name, such as `GDA2020 / MGA zone 55`.
    pub name: String,
    pub projection: Projection,
}

fn tm(ellipsoid: Ellipsoid, lon0: f64, k0: f64, fe: f64, fn_: f64) -> Projection {
    Projection::TransverseMercator {
        ellipsoid,
        lon0,
        lat0: 0.0,
        k0,
        false_easting: fe,
        false_northing: fn_,
    }
}

/// UTM zone `zone`'s central meridian.
fn utm_meridian(zone: u32) -> f64 {
    f64::from(zone) * 6.0 - 183.0
}

fn utm(ellipsoid: Ellipsoid, zone: u32, south: bool) -> Projection {
    tm(
        ellipsoid,
        utm_meridian(zone),
        0.9996,
        500_000.0,
        if south { 10_000_000.0 } else { 0.0 },
    )
}

impl Crs {
    /// The coordinate system for an EPSG code, written `EPSG:7855`,
    /// `epsg:7855`, or `7855`; `None` for a code this module does not know.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Crs> {
        let trimmed = code.trim();
        let digits = trimmed
            .strip_prefix("EPSG:")
            .or_else(|| trimmed.strip_prefix("epsg:"))
            .or_else(|| trimmed.strip_prefix("urn:ogc:def:crs:EPSG::"))
            .unwrap_or(trimmed);
        let n: u32 = digits.parse().ok()?;
        let (name, projection) = match n {
            4326 => ("WGS 84".to_owned(), Projection::Geographic),
            4283 => ("GDA94".to_owned(), Projection::Geographic),
            7844 => ("GDA2020".to_owned(), Projection::Geographic),
            4258 => ("ETRS89".to_owned(), Projection::Geographic),
            4269 => ("NAD83".to_owned(), Projection::Geographic),
            4167 => ("NZGD2000".to_owned(), Projection::Geographic),
            4619 => ("SWEREF99".to_owned(), Projection::Geographic),
            3857 => (
                "WGS 84 / Pseudo-Mercator".to_owned(),
                Projection::WebMercator,
            ),
            32601..=32660 => (
                format!("WGS 84 / UTM zone {}N", n - 32600),
                utm(Ellipsoid::WGS84, n - 32600, false),
            ),
            32701..=32760 => (
                format!("WGS 84 / UTM zone {}S", n - 32700),
                utm(Ellipsoid::WGS84, n - 32700, true),
            ),
            25828..=25838 => (
                format!("ETRS89 / UTM zone {}N", n - 25800),
                utm(Ellipsoid::GRS80, n - 25800, false),
            ),
            26901..=26923 => (
                format!("NAD83 / UTM zone {}N", n - 26900),
                utm(Ellipsoid::GRS80, n - 26900, false),
            ),
            28348..=28358 => (
                format!("GDA94 / MGA zone {}", n - 28300),
                utm(Ellipsoid::GRS80, n - 28300, true),
            ),
            7846..=7859 => (
                format!("GDA2020 / MGA zone {}", n - 7800),
                utm(Ellipsoid::GRS80, n - 7800, true),
            ),
            2193 => (
                "NZGD2000 / New Zealand Transverse Mercator 2000".to_owned(),
                tm(Ellipsoid::GRS80, 173.0, 0.9996, 1_600_000.0, 10_000_000.0),
            ),
            3006 => (
                "SWEREF99 TM".to_owned(),
                tm(Ellipsoid::GRS80, 15.0, 0.9996, 500_000.0, 0.0),
            ),
            _ => return None,
        };
        Some(Crs {
            code: format!("EPSG:{n}"),
            name,
            projection,
        })
    }

    /// Longitude and latitude (degrees) of projected `(x, y)`.
    #[must_use]
    pub fn to_lon_lat(&self, x: f64, y: f64) -> (f64, f64) {
        match self.projection {
            Projection::Geographic => (x, y),
            Projection::WebMercator => {
                let r = Ellipsoid::WGS84.a;
                ((x / r).to_degrees(), (y / r).sinh().atan().to_degrees())
            }
            Projection::TransverseMercator {
                ellipsoid,
                lon0,
                lat0,
                k0,
                false_easting,
                false_northing,
            } => {
                let s = Series::new(ellipsoid);
                let y0 = k0 * s.big_a * s.xi_eta(lat0.to_radians(), 0.0).0;
                let xi = (y - false_northing + y0) / (k0 * s.big_a);
                let eta = (x - false_easting) / (k0 * s.big_a);
                let (lat, dlon) = s.inverse(xi, eta);
                (wrap(lon0 + dlon.to_degrees()), lat.to_degrees())
            }
        }
    }

    /// Projected `(x, y)` of longitude and latitude (degrees).
    #[must_use]
    pub fn from_lon_lat(&self, lon: f64, lat: f64) -> (f64, f64) {
        match self.projection {
            Projection::Geographic => (lon, lat),
            Projection::WebMercator => {
                let r = Ellipsoid::WGS84.a;
                let lat = lat.clamp(-85.051_128_78, 85.051_128_78).to_radians();
                (r * lon.to_radians(), r * (lat.tan() + 1.0 / lat.cos()).ln())
            }
            Projection::TransverseMercator {
                ellipsoid,
                lon0,
                lat0,
                k0,
                false_easting,
                false_northing,
            } => {
                let s = Series::new(ellipsoid);
                let y0 = k0 * s.big_a * s.xi_eta(lat0.to_radians(), 0.0).0;
                let (xi, eta) = s.xi_eta(lat.to_radians(), wrap(lon - lon0).to_radians());
                (
                    false_easting + k0 * s.big_a * eta,
                    false_northing + k0 * s.big_a * xi - y0,
                )
            }
        }
    }
}

/// A longitude in `[-180, 180)`.
fn wrap(lon: f64) -> f64 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

/// Krüger's series for one ellipsoid.
struct Series {
    e: f64,
    big_a: f64,
    alpha: [f64; 6],
    beta: [f64; 6],
}

impl Series {
    fn new(ell: Ellipsoid) -> Self {
        let f = ell.f;
        let n = f / (2.0 - f);
        let (n2, n3) = (n * n, n * n * n);
        let (n4, n5, n6) = (n3 * n, n3 * n2, n3 * n3);
        let big_a = ell.a / (1.0 + n) * (1.0 + n2 / 4.0 + n4 / 64.0 + n6 / 256.0);
        let alpha = [
            n / 2.0 - 2.0 * n2 / 3.0 + 5.0 * n3 / 16.0 + 41.0 * n4 / 180.0 - 127.0 * n5 / 288.0
                + 7891.0 * n6 / 37800.0,
            13.0 * n2 / 48.0 - 3.0 * n3 / 5.0 + 557.0 * n4 / 1440.0 + 281.0 * n5 / 630.0
                - 1_983_433.0 * n6 / 1_935_360.0,
            61.0 * n3 / 240.0 - 103.0 * n4 / 140.0
                + 15061.0 * n5 / 26880.0
                + 167_603.0 * n6 / 181_440.0,
            49561.0 * n4 / 161_280.0 - 179.0 * n5 / 168.0 + 6_601_661.0 * n6 / 7_257_600.0,
            34729.0 * n5 / 80640.0 - 3_418_889.0 * n6 / 1_995_840.0,
            212_378_941.0 * n6 / 319_334_400.0,
        ];
        let beta = [
            n / 2.0 - 2.0 * n2 / 3.0 + 37.0 * n3 / 96.0 - n4 / 360.0 - 81.0 * n5 / 512.0
                + 96199.0 * n6 / 604_800.0,
            n2 / 48.0 + n3 / 15.0 - 437.0 * n4 / 1440.0 + 46.0 * n5 / 105.0
                - 1_118_711.0 * n6 / 3_870_720.0,
            17.0 * n3 / 480.0 - 37.0 * n4 / 840.0 - 209.0 * n5 / 4480.0 + 5569.0 * n6 / 90720.0,
            4397.0 * n4 / 161_280.0 - 11.0 * n5 / 504.0 - 830_251.0 * n6 / 7_257_600.0,
            4583.0 * n5 / 161_280.0 - 108_847.0 * n6 / 3_991_680.0,
            20_648_693.0 * n6 / 638_668_800.0,
        ];
        Self {
            e: (f * (2.0 - f)).sqrt(),
            big_a,
            alpha,
            beta,
        }
    }

    /// The conformal latitude's tangent for geodetic `tan(lat)`.
    fn tau_prime(&self, tau: f64) -> f64 {
        let e = self.e;
        let sigma = (e * (e * tau / tau.hypot(1.0)).atanh()).sinh();
        tau * sigma.hypot(1.0) - sigma * tau.hypot(1.0)
    }

    /// Normalised northing and easting `(ξ, η)` of geodetic latitude `lat`
    /// at `dlon` from the central meridian (radians).
    fn xi_eta(&self, lat: f64, dlon: f64) -> (f64, f64) {
        let tp = self.tau_prime(lat.tan());
        let xi1 = tp.atan2(dlon.cos());
        let eta1 = (dlon.sin() / tp.hypot(dlon.cos())).asinh();
        let (mut xi, mut eta) = (xi1, eta1);
        for (j, a) in self.alpha.iter().enumerate() {
            let k = 2.0 * (j as f64 + 1.0);
            xi += a * (k * xi1).sin() * (k * eta1).cosh();
            eta += a * (k * xi1).cos() * (k * eta1).sinh();
        }
        (xi, eta)
    }

    /// Geodetic latitude and longitude from the central meridian (radians)
    /// of normalised `(ξ, η)`.
    fn inverse(&self, xi: f64, eta: f64) -> (f64, f64) {
        let (mut xi1, mut eta1) = (xi, eta);
        for (j, b) in self.beta.iter().enumerate() {
            let k = 2.0 * (j as f64 + 1.0);
            xi1 -= b * (k * xi).sin() * (k * eta).cosh();
            eta1 -= b * (k * xi).cos() * (k * eta).sinh();
        }
        let tp = xi1.sin() / xi1.cos().hypot(eta1.sinh());
        let dlon = eta1.sinh().atan2(xi1.cos());
        // Geodetic tan(lat) from the conformal one, by Newton's method.
        let e2 = self.e * self.e;
        let mut tau = tp;
        for _ in 0..8 {
            let t1 = self.tau_prime(tau);
            let step = (tp - t1) * (1.0 + (1.0 - e2) * tau * tau)
                / ((1.0 - e2) * t1.hypot(1.0) * tau.hypot(1.0));
            tau += step;
            if step.abs() <= 1e-14 * tau.abs().max(1.0) {
                break;
            }
        }
        let lat = tau.atan();
        debug_assert!(lat.abs() <= PI / 2.0);
        (lat, dlon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(EPSG, lon, lat, x, y)` from PROJ 9.8.1 (pyproj 3.8), each from the
    /// coordinate system's own geographic system, so without a datum shift.
    /// The `28355` point is Flinders Peak, the GDA Technical Manual's
    /// example (E 273 741.297, N 5 796 489.777).
    #[allow(clippy::unreadable_literal)] // as PROJ printed them
    const PROJ: &[(u32, f64, f64, f64, f64)] = &[
        (7855, 146.8, -19.26, 478982.8975, 7870391.6169),
        (7855, 144.0, -25.0, 197181.3122, 7231699.7813),
        (7855, 150.3, -12.0, 859417.7940, 8671292.6155),
        (
            28355,
            144.4248678889,
            -37.9510334167,
            273741.2966,
            5796489.7769,
        ),
        (32633, 15.0, 52.0, 500000.0000, 5761038.2126),
        (32633, 12.1, 70.5, 391995.4329, 7824210.6006),
        (32633, 17.9, 0.5, 822823.9626, 55336.3776),
        (32755, 147.0, -42.9, 500000.0000, 5250289.9365),
        (32755, 144.2, -10.0, 193016.9630, 8893284.1976),
        (25832, 9.5, 48.7, 536790.3393, 5394227.6772),
        (25832, 6.1, 54.0, 309931.3719, 5987414.5397),
        (26915, -93.2, 44.9, 484209.5454, 4971861.2188),
        (2193, 174.76, -36.85, 1756911.9449, 5920321.8182),
        (2193, 168.6, -46.4, 1261777.2779, 4852094.4370),
        (3006, 18.07, 59.33, 674647.8821, 6580824.5756),
        (3006, 11.0, 56.0, 250604.6672, 6213301.5872),
        (3857, 146.8, -19.26, 16341701.2485, -2185570.7470),
        (3857, -0.1, 51.5, -11131.9491, 6710219.0832),
    ];

    #[test]
    fn matches_proj_both_ways() {
        for &(code, lon, lat, x, y) in PROJ {
            let crs = Crs::from_code(&code.to_string()).unwrap();
            let (px, py) = crs.from_lon_lat(lon, lat);
            assert!(
                (px - x).abs() < 1e-3 && (py - y).abs() < 1e-3,
                "{code} forward: ({px}, {py}) against ({x}, {y})"
            );
            let (plon, plat) = crs.to_lon_lat(x, y);
            assert!(
                (plon - lon).abs() < 1e-8 && (plat - lat).abs() < 1e-8,
                "{code} inverse: ({plon}, {plat}) against ({lon}, {lat})"
            );
        }
    }

    #[test]
    fn reads_codes_and_names_zones() {
        let crs = Crs::from_code("EPSG:7855").unwrap();
        assert_eq!(crs.code, "EPSG:7855");
        assert_eq!(crs.name, "GDA2020 / MGA zone 55");
        assert_eq!(
            Crs::from_code(" epsg:32755 ").unwrap().name,
            "WGS 84 / UTM zone 55S"
        );
        assert_eq!(
            Crs::from_code("urn:ogc:def:crs:EPSG::4326")
                .unwrap()
                .projection,
            Projection::Geographic
        );
        assert!(Crs::from_code("EPSG:27700").is_none());
        assert!(Crs::from_code("not a code").is_none());
    }
}
