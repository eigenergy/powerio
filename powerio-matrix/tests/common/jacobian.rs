use powerio_prob::{BalancedOperatingPointBuilder, OperatingPoint};
use powerio_tx::BalancedNetwork;

/// Nonuniform voltage magnitudes and angles (radians) exercise all four
/// derivative blocks. Each call builds an independent operating point series.
pub(super) fn operating_point(
    net: &BalancedNetwork,
    label: &str,
) -> OperatingPoint<BalancedNetwork> {
    let n = net.buses().len();
    let vm: Vec<f64> = (0..n)
        .map(|k| 1.0 + 0.01 * (k as f64) / (n as f64))
        .collect();
    let va: Vec<f64> = (0..n)
        .map(|k| (2.0 * (k as f64) / (n as f64)).to_radians())
        .collect();
    let series = BalancedOperatingPointBuilder::new(
        net.clone(),
        vec![powerio_core::TimePoint::new(label, None).unwrap()],
    )
    .bus_voltage_magnitudes(vm)
    .bus_voltage_angles(va)
    .build()
    .unwrap();
    series.get(0).unwrap().clone()
}
