// SPDX-License-Identifier: Apache-2.0

//! Units and their conversion (owner, 2026-12-15; mockup 32 "Convert"): the nine
//! kinds, each unit with its exact factor to the kind's base unit (the SI or the
//! international definitions: the inch is 0.0254 m, the pound 0.45359237 kg, the US
//! gallon 3.785411784 L); temperature by its formulas. The unit lists are PROPOSAL.

use crate::rates::{self, Rates};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Currency,
    Length,
    Area,
    Volume,
    Weight,
    Temperature,
    Speed,
    Time,
    Data,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::Currency,
        Kind::Length,
        Kind::Area,
        Kind::Volume,
        Kind::Weight,
        Kind::Temperature,
        Kind::Speed,
        Kind::Time,
        Kind::Data,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Currency => "Currency",
            Kind::Length => "Length",
            Kind::Area => "Area",
            Kind::Volume => "Volume",
            Kind::Weight => "Weight",
            Kind::Temperature => "Temperature",
            Kind::Speed => "Speed",
            Kind::Time => "Time",
            Kind::Data => "Data",
        }
    }

    /// The units of a kind other than currency (currencies come from the rates).
    pub fn units(self) -> &'static [Unit] {
        match self {
            Kind::Currency => &[],
            Kind::Length => LENGTH,
            Kind::Area => AREA,
            Kind::Volume => VOLUME,
            Kind::Weight => WEIGHT,
            Kind::Temperature => TEMPERATURE,
            Kind::Speed => SPEED,
            Kind::Time => TIME,
            Kind::Data => DATA,
        }
    }

    /// The two units a kind opens with (indexes into `units`; currency: EUR and DKK,
    /// as the mockup).
    pub fn default_pair(self) -> (&'static str, &'static str) {
        match self {
            Kind::Currency => ("EUR", "DKK"),
            Kind::Length => ("km", "mi"),
            Kind::Area => ("m²", "ft²"),
            Kind::Volume => ("L", "gal"),
            Kind::Weight => ("kg", "lb"),
            Kind::Temperature => ("°C", "°F"),
            Kind::Speed => ("km/h", "mph"),
            Kind::Time => ("h", "min"),
            Kind::Data => ("GB", "GiB"),
        }
    }
}

/// A unit: its short code, its name and how much of the base unit one of it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    pub code: &'static str,
    pub name: &'static str,
    pub factor: f64,
}

const fn u(code: &'static str, name: &'static str, factor: f64) -> Unit {
    Unit { code, name, factor }
}

/// Metres.
const LENGTH: &[Unit] = &[
    u("mm", "Millimetre", 0.001),
    u("cm", "Centimetre", 0.01),
    u("m", "Metre", 1.0),
    u("km", "Kilometre", 1000.0),
    u("in", "Inch", 0.0254),
    u("ft", "Foot", 0.3048),
    u("yd", "Yard", 0.9144),
    u("mi", "Mile", 1609.344),
    u("nmi", "Nautical mile", 1852.0),
];

/// Square metres.
const AREA: &[Unit] = &[
    u("cm²", "Square centimetre", 0.0001),
    u("m²", "Square metre", 1.0),
    u("ha", "Hectare", 10_000.0),
    u("km²", "Square kilometre", 1_000_000.0),
    u("in²", "Square inch", 0.000_645_16),
    u("ft²", "Square foot", 0.092_903_04),
    u("yd²", "Square yard", 0.836_127_36),
    u("ac", "Acre", 4_046.856_422_4),
    u("mi²", "Square mile", 2_589_988.110_336),
];

/// Litres.
const VOLUME: &[Unit] = &[
    u("mL", "Millilitre", 0.001),
    u("L", "Litre", 1.0),
    u("m³", "Cubic metre", 1000.0),
    u("tsp", "Teaspoon (US)", 0.004_928_921_593_75),
    u("tbsp", "Tablespoon (US)", 0.014_786_764_781_25),
    u("fl oz", "Fluid ounce (US)", 0.029_573_529_562_5),
    u("cup", "Cup (US)", 0.236_588_236_5),
    u("pt", "Pint (US)", 0.473_176_473),
    u("gal", "Gallon (US)", 3.785_411_784),
    u("gal (UK)", "Gallon (UK)", 4.546_09),
];

/// Kilograms.
const WEIGHT: &[Unit] = &[
    u("mg", "Milligram", 0.000_001),
    u("g", "Gram", 0.001),
    u("kg", "Kilogram", 1.0),
    u("t", "Tonne", 1000.0),
    u("oz", "Ounce", 0.028_349_523_125),
    u("lb", "Pound", 0.453_592_37),
    u("st", "Stone", 6.350_293_18),
];

/// The factor is not used: temperature goes by [`to_kelvin`] and [`from_kelvin`].
const TEMPERATURE: &[Unit] = &[
    u("°C", "Celsius", 1.0),
    u("°F", "Fahrenheit", 1.0),
    u("K", "Kelvin", 1.0),
];

/// Metres a second.
const SPEED: &[Unit] = &[
    u("m/s", "Metres a second", 1.0),
    u("km/h", "Kilometres an hour", 1.0 / 3.6),
    u("mph", "Miles an hour", 0.447_04),
    u("kn", "Knot", 1852.0 / 3600.0),
    u("ft/s", "Feet a second", 0.3048),
];

/// Seconds (a year is 365.25 days, PROPOSAL).
const TIME: &[Unit] = &[
    u("ms", "Millisecond", 0.001),
    u("s", "Second", 1.0),
    u("min", "Minute", 60.0),
    u("h", "Hour", 3600.0),
    u("d", "Day", 86_400.0),
    u("wk", "Week", 604_800.0),
    u("yr", "Year", 31_557_600.0),
];

/// Bytes.
const DATA: &[Unit] = &[
    u("bit", "Bit", 0.125),
    u("B", "Byte", 1.0),
    u("kB", "Kilobyte", 1e3),
    u("MB", "Megabyte", 1e6),
    u("GB", "Gigabyte", 1e9),
    u("TB", "Terabyte", 1e12),
    u("KiB", "Kibibyte", 1024.0),
    u("MiB", "Mebibyte", 1_048_576.0),
    u("GiB", "Gibibyte", 1_073_741_824.0),
    u("TiB", "Tebibyte", 1_099_511_627_776.0),
];

fn to_kelvin(code: &str, v: f64) -> f64 {
    match code {
        "°C" => v + 273.15,
        "°F" => (v - 32.0) * 5.0 / 9.0 + 273.15,
        _ => v,
    }
}

fn from_kelvin(code: &str, k: f64) -> f64 {
    match code {
        "°C" => k - 273.15,
        "°F" => (k - 273.15) * 9.0 / 5.0 + 32.0,
        _ => k,
    }
}

/// A unit of a kind by its code.
pub fn find(kind: Kind, code: &str) -> Option<&'static Unit> {
    kind.units().iter().find(|u| u.code == code)
}

/// `value` in unit `from` as unit `to` of `kind` (currencies through `rates`). None
/// when a unit is unknown (or a currency has no rate), or the answer is not finite.
pub fn convert(kind: Kind, from: &str, to: &str, value: f64, rates: Option<&Rates>) -> Option<f64> {
    let out = match kind {
        Kind::Currency => {
            let rates = rates?;
            value / rates::per_euro(rates, from)? * rates::per_euro(rates, to)?
        }
        Kind::Temperature => {
            find(kind, from)?;
            find(kind, to)?;
            from_kelvin(to, to_kelvin(from, value))
        }
        _ => {
            if from == to {
                value
            } else {
                value * find(kind, from)?.factor / find(kind, to)?.factor
            }
        }
    };
    out.is_finite().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::number::show;

    fn c(kind: Kind, from: &str, to: &str, v: f64) -> String {
        show(convert(kind, from, to, v, None).expect("converts"))
    }

    #[test]
    fn exact_factors() {
        assert_eq!(c(Kind::Length, "in", "cm", 1.0), "2.54");
        assert_eq!(c(Kind::Length, "mi", "km", 1.0), "1.609344");
        assert_eq!(c(Kind::Length, "km", "mi", 1.0), "0.6213711922");
        assert_eq!(c(Kind::Length, "ft", "in", 1.0), "12");
        assert_eq!(c(Kind::Length, "nmi", "m", 1.0), "1,852");
        assert_eq!(c(Kind::Area, "ac", "m²", 1.0), "4,046.856422");
        assert_eq!(c(Kind::Area, "ha", "m²", 1.0), "10,000");
        assert_eq!(c(Kind::Volume, "gal", "L", 1.0), "3.785411784");
        assert_eq!(c(Kind::Volume, "cup", "fl oz", 1.0), "8");
        assert_eq!(c(Kind::Weight, "lb", "oz", 1.0), "16");
        assert_eq!(c(Kind::Weight, "st", "lb", 1.0), "14");
        assert_eq!(c(Kind::Weight, "lb", "kg", 1.0), "0.45359237");
        assert_eq!(c(Kind::Speed, "km/h", "m/s", 36.0), "10");
        assert_eq!(c(Kind::Speed, "mph", "km/h", 1.0), "1.609344");
        assert_eq!(c(Kind::Speed, "kn", "km/h", 1.0), "1.852");
        assert_eq!(c(Kind::Time, "d", "h", 1.0), "24");
        assert_eq!(c(Kind::Time, "wk", "min", 1.0), "10,080");
        assert_eq!(c(Kind::Data, "GiB", "MiB", 1.0), "1,024");
        assert_eq!(c(Kind::Data, "GB", "GiB", 1.0), "0.9313225746");
        assert_eq!(c(Kind::Data, "B", "bit", 1.0), "8");
        assert_eq!(c(Kind::Length, "m", "m", 7.0), "7");
    }

    #[test]
    fn temperature_by_formula() {
        assert_eq!(c(Kind::Temperature, "°C", "°F", 100.0), "212");
        assert_eq!(c(Kind::Temperature, "°F", "°C", 32.0), "0");
        assert_eq!(c(Kind::Temperature, "°C", "K", 0.0), "273.15");
        assert_eq!(c(Kind::Temperature, "°F", "°C", -40.0), "−40");
        assert_eq!(c(Kind::Temperature, "K", "°F", 0.0), "−459.67");
    }

    #[test]
    fn every_unit_is_reachable_and_round_trips() {
        for kind in Kind::ALL {
            let (a, b) = kind.default_pair();
            if kind == Kind::Currency {
                continue;
            }
            assert!(
                find(kind, a).is_some() && find(kind, b).is_some(),
                "{kind:?}"
            );
            let mut codes: Vec<_> = kind.units().iter().map(|u| u.code).collect();
            codes.sort_unstable();
            codes.dedup();
            assert_eq!(codes.len(), kind.units().len(), "{kind:?}: codes unique");
            for x in kind.units() {
                for y in kind.units() {
                    let there = convert(kind, x.code, y.code, 12.5, None).unwrap();
                    let back = convert(kind, y.code, x.code, there, None).unwrap();
                    assert!((back - 12.5).abs() < 1e-9, "{kind:?} {} {}", x.code, y.code);
                }
            }
        }
        assert_eq!(convert(Kind::Length, "furlong", "m", 1.0, None), None);
        assert_eq!(convert(Kind::Currency, "EUR", "DKK", 1.0, None), None);
    }
}
