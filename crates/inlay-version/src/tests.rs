use super::*;

#[test]
fn only_valid_calendar_releases_are_accepted() {
    assert_eq!(Release::parse(VERSION), Some(CURRENT));
    for version in ["00.0229.1", "28.0229.1", "27.0101.65535"] {
        assert!(Release::parse(version).is_some(), "{version}");
    }
    for version in [
        "",
        "0.0.107",
        "v26.1227.1",
        "26.101.1",
        "26.0101.0",
        "26.1227.01",
        "26.1227.1-beta",
        "26.1227.1+2",
        "26.1227.65536",
        "26.0229.1",
        "26.0001.1",
        "26.1301.1",
        "26.0431.1",
        "26.1200.1",
        "26.1二3.1",
    ] {
        assert!(Release::parse(version).is_none(), "{version}");
    }
}

#[test]
fn date_then_numeric_revision_determines_update_order() {
    let releases = ["26.1227.9", "26.1227.10", "26.1228.1", "27.0101.1"];
    assert!(
        releases
            .map(|v| Release::parse(v).unwrap())
            .windows(2)
            .all(|p| p[0] < p[1])
    );
}
