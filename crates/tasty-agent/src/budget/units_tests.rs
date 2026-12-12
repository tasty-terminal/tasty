use super::units::*;

#[test]
fn cpu_accepts_cores_fractions_and_millicores() {
    assert_eq!(parse_cpu("2", Rounding::Up), Ok(2000));
    assert_eq!(parse_cpu("0.5", Rounding::Up), Ok(500));
    assert_eq!(parse_cpu(".25", Rounding::Up), Ok(250));
    assert_eq!(parse_cpu("500m", Rounding::Up), Ok(500));
    assert_eq!(parse_cpu("0", Rounding::Up), Ok(0));
    for bad in ["", "m", "2.", "-1", "1.5m", "two", "1e3"] {
        assert!(parse_cpu(bad, Rounding::Up).is_err(), "{bad:?}");
    }
}

#[test]
fn a_request_rounds_up_and_a_budget_rounds_down() {
    // 1.5m 는 요구량이면 2m(예약이 모자라지 않게), 예산이면 1m(예산이 커지지 않게).
    assert_eq!(parse_cpu("0.0015", Rounding::Up), Ok(2));
    assert_eq!(parse_cpu("0.0015", Rounding::Down), Ok(1));
    assert_eq!(parse_cpu("0.0010000001", Rounding::Up), Ok(2));
    assert_eq!(parse_cpu("0.0010000001", Rounding::Down), Ok(1));
    assert_eq!(parse_memory("1025Ki", Rounding::Up), Ok(2));
    assert_eq!(parse_memory("1025Ki", Rounding::Down), Ok(1));
    assert_eq!(parse_memory("9Gi", Rounding::Up), Ok(9 * 1024));
    assert_eq!(parse_memory("1048576", Rounding::Down), Ok(1));
}

#[test]
fn cpu_below_one_millicore_is_refused() {
    for rounding in [Rounding::Up, Rounding::Down] {
        for tiny in [
            "0.0005",
            "0.0000001",
            "0.0000000000001",
            "0.000999",
            "0.000999999",
            "0.0009999999999",
        ] {
            let e = parse_cpu(tiny, rounding).unwrap_err();
            assert!(e.contains("smaller than 1m"), "{tiny} {rounding:?}: {e}");
        }
        // 정확히 1m 는 받는다. 0 은 양수가 아니라 받는다.
        assert_eq!(parse_cpu("1m", rounding), Ok(1));
        assert_eq!(parse_cpu("0.001", rounding), Ok(1));
        assert_eq!(parse_cpu("0.0010", rounding), Ok(1));
        assert_eq!(parse_cpu("0", rounding), Ok(0));
        assert_eq!(parse_cpu("0.000", rounding), Ok(0));
        assert_eq!(parse_cpu("000m", rounding), Ok(0));
    }
}

#[test]
fn millicores_that_overflow_are_refused_as_above_the_cap() {
    // u128::MAX / 1000 는 1000 을 곱해도 넘치지 않고, 1 을 더하면 넘친다.
    let last = (u128::MAX / 1000).to_string();
    let first = (u128::MAX / 1000 + 1).to_string();
    for text in [
        format!("{last}m"),
        format!("{first}m"),
        format!("{}m", u128::MAX),
        format!("{}0m", u128::MAX),
        format!("{}0", u128::MAX),
    ] {
        let e = parse_cpu(&text, Rounding::Up).unwrap_err();
        assert!(e.contains("above"), "{text}: {e}");
    }
    assert_eq!(parse_cpu("1000000m", Rounding::Up), Ok(1_000_000));
    assert!(
        parse_cpu("1000001m", Rounding::Up)
            .unwrap_err()
            .contains("above")
    );
}

#[test]
fn a_budget_below_one_mib_becomes_zero_and_takes_no_positive_request() {
    let mib = parse_memory("1023Ki", Rounding::Down).unwrap();
    assert_eq!(mib, 0);
    let budget = Budget {
        cpu_millis: None,
        memory_mib: Some(mib),
    };
    assert!(budget.exceeded_by(Amount {
        cpu_millis: 0,
        memory_mib: 1,
    }));
    assert!(!budget.exceeded_by(Amount::default()));
}

#[test]
fn values_above_the_caps_are_refused() {
    assert_eq!(parse_cpu("1000", Rounding::Up), Ok(MAX_CPU_MILLIS));
    assert!(parse_cpu("1000.001", Rounding::Up).is_err());
    assert!(parse_cpu("1000001m", Rounding::Up).is_err());
    assert_eq!(
        parse_memory("4095Ti", Rounding::Down),
        Ok(4095 * 1024 * 1024)
    );
    assert!(parse_memory("4096Ti", Rounding::Down).is_err());
    assert!(
        parse_memory(
            "99999999999999999999999999999999999999999Ti",
            Rounding::Down
        )
        .is_err()
    );
}

#[test]
fn memory_accepts_binary_suffixes_and_plain_bytes() {
    assert_eq!(parse_memory("512Mi", Rounding::Up), Ok(512));
    assert_eq!(parse_memory("1Ti", Rounding::Up), Ok(1024 * 1024));
    assert_eq!(parse_memory("1", Rounding::Up), Ok(1));
    assert_eq!(parse_memory("0", Rounding::Up), Ok(0));
    for bad in ["", "Gi", "1.5Gi", "1G", "1GB", "-1Gi"] {
        assert!(parse_memory(bad, Rounding::Up).is_err(), "{bad:?}");
    }
}

#[test]
fn a_request_object_reads_cpu_and_memory_and_refuses_other_fields() {
    let a = parse_request(&serde_json::json!({"cpu": "2", "memory": "9Gi"})).unwrap();
    assert_eq!(
        a,
        Amount {
            cpu_millis: 2000,
            memory_mib: 9216,
        }
    );
    assert_eq!(
        parse_request(&serde_json::json!({"cpu": 1})).unwrap(),
        Amount {
            cpu_millis: 1000,
            memory_mib: 0,
        }
    );
    assert_eq!(
        parse_request(&serde_json::json!({})).unwrap(),
        Amount::default()
    );
    assert!(parse_request(&serde_json::json!({"cpu": "1", "limit": "2"})).is_err());
    assert!(parse_request(&serde_json::json!({"memory": 9})).is_err());
    assert!(parse_request(&serde_json::json!("2")).is_err());
}

#[test]
fn amounts_format_back_to_readable_values() {
    assert_eq!(format_cpu(2000), "2");
    assert_eq!(format_cpu(500), "500m");
    assert_eq!(format_memory(9216), "9Gi");
    assert_eq!(format_memory(1024 * 1024), "1Ti");
    assert_eq!(format_memory(100), "100Mi");
    assert_eq!(format_memory(0), "0Mi");
}

/// 설정 칸은 상한을 넘는 값을 상한으로 맞추고 읽을 수 없는 글자는 버리므로, 둘을 갈라 읽는다.
#[test]
fn a_settings_field_tells_an_over_cap_value_from_unreadable_text() {
    let cpu = |t| read_field(t, parse_cpu, Rounding::Down);
    let mem = |t| read_field(t, parse_memory, Rounding::Down);
    assert_eq!(cpu("  "), FieldRead::Empty);
    assert_eq!(cpu("1500m"), FieldRead::Value(1500));
    assert_eq!(cpu("2000"), FieldRead::Above);
    assert_eq!(cpu("1000001m"), FieldRead::Above);
    assert_eq!(cpu("4 cores"), FieldRead::Unreadable);
    assert_eq!(cpu("0.0001"), FieldRead::Unreadable);
    assert_eq!(mem("48Gi"), FieldRead::Value(48 * 1024));
    assert_eq!(mem("512Ki"), FieldRead::Value(0));
    assert_eq!(mem("4294967296Mi"), FieldRead::Above);
    assert_eq!(mem("5Ti5"), FieldRead::Unreadable);
}
