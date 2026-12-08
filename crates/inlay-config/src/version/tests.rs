//! `version` 的测试：预发布版本与旧格式版本号的排序稳定。

use super::*;

#[test]
fn prereleases_and_legacy_versions_have_stable_order() {
    let ordered = [
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
        "1.0.0.1",
    ];
    for pair in ordered.windows(2) {
        assert_eq!(
            compare_versions(pair[0], pair[1]),
            Ordering::Less,
            "{pair:?}"
        );
        assert_eq!(compare_versions(pair[1], pair[0]), Ordering::Greater);
    }
    assert_eq!(
        compare_versions("1.0.0+build.1", "1.0.0+build.2"),
        Ordering::Equal
    );
    assert_eq!(compare_versions("1.0", "1.0.0"), Ordering::Equal);
    assert_eq!(compare_versions("0.1.368.1", "0.1.368"), Ordering::Greater);
}

/// 属性测试：`compare_versions` 满足全预序公理（自反、反对称、传递）、前导零等价、尾部补零等价及预发布优先级。
#[test]
fn prop_compare_versions_preorder_and_zero_equivalence() {
    // 显式回归（commit 7691a40）：前导零不同的版本必须相等。
    assert_eq!(compare_versions("0.0.001", "0.0.1"), Ordering::Equal);
    assert_eq!(compare_versions("0.0.002", "0.0.02"), Ordering::Equal);
    // 显式回归：尾部补零在 4 段版本下保持一致，正式版恒大于同核心版本的预发布。
    assert_eq!(compare_versions("1.0.0", "1.0.0.0"), Ordering::Equal);
    assert_eq!(compare_versions("1.0.0.0-alpha", "1.0.0"), Ordering::Less);
    assert_eq!(
        compare_versions("1.0.0", "1.0.0.0-alpha"),
        Ordering::Greater
    );
    // 超出 u64 范围的超大数字段按真实数值比较，不得溢出归零。
    assert_eq!(
        compare_versions("1.0.99999999999999999999", "1.0.2"),
        Ordering::Greater
    );

    let mut seed = 0x1337_beef_cafe_babe_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    let segs = [
        "0",
        "00",
        "1",
        "001",
        "2",
        "10",
        "010",
        "999999999999999999999",
    ];
    let pres = [
        "",
        "-alpha",
        "-alpha.1",
        "-alpha.01",
        "-alpha.beta",
        "-beta.2",
        "-beta.11",
    ];
    let builds = ["", "+b1", "+build.42"];
    let mut make_version = || {
        let n = 1 + (next() as usize % 5);
        let mut s = String::new();
        for i in 0..n {
            if i > 0 {
                s.push('.');
            }
            s.push_str(segs[(next() as usize) % segs.len()]);
        }
        s.push_str(pres[(next() as usize) % pres.len()]);
        s.push_str(builds[(next() as usize) % builds.len()]);
        s
    };

    let pool: Vec<String> = (0..60).map(|_| make_version()).collect();
    for a in &pool {
        // 自反性。
        assert_eq!(compare_versions(a, a), Ordering::Equal, "{a}");
        // 加 `.0` 或构建元数据不改变等价类（无预发布时）。
        if !a.contains('-') && !a.contains('+') {
            assert_eq!(
                compare_versions(a, &format!("{a}.0")),
                Ordering::Equal,
                "{a}"
            );
            assert_eq!(
                compare_versions(a, &format!("{a}+meta")),
                Ordering::Equal,
                "{a}"
            );
            assert_eq!(
                compare_versions(&format!("{a}-alpha"), a),
                Ordering::Less,
                "{a}"
            );
        }
    }
    // 反对称性与传递性。
    for i in 0..pool.len() {
        for j in 0..pool.len() {
            let ab = compare_versions(&pool[i], &pool[j]);
            let ba = compare_versions(&pool[j], &pool[i]);
            assert_eq!(ab, ba.reverse(), "{} vs {}", pool[i], pool[j]);
            for k in 0..15 {
                let c = &pool[(i * 7 + j * 13 + k) % pool.len()];
                let bc = compare_versions(&pool[j], c);
                let ac = compare_versions(&pool[i], c);
                if ab == Ordering::Less && bc != Ordering::Greater {
                    assert_eq!(ac, Ordering::Less, "{} < {} <= {c}", pool[i], pool[j]);
                }
                if ab == Ordering::Equal && bc == Ordering::Equal {
                    assert_eq!(ac, Ordering::Equal, "{} == {} == {c}", pool[i], pool[j]);
                }
            }
        }
    }
}
