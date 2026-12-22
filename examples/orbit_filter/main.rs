use spacehound::orbit_filter::{filter, load_scan, render, OrbitFilter};
use std::error::Error;
use std::io;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("orbit_filter")
        .join("targets.json");
    let scan = load_scan(&input).map_err(io::Error::other)?;

    let default_report = filter(&scan, &OrbitFilter::default()).map_err(io::Error::other)?;
    println!("{}", render(&default_report));

    let bounded_filter = OrbitFilter {
        min_altitude_km: Some(200.0),
        max_altitude_km: Some(400.0),
        min_inclination_deg: Some(30.0),
        max_inclination_deg: Some(60.0),
    };
    let bounded_report = filter(&scan, &bounded_filter).map_err(io::Error::other)?;
    println!("{}", render(&bounded_report));

    Ok(())
}
