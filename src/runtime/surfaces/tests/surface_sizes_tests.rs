use super::*;

fn size(event: PendingHostEvent) -> (u32, Size) {
    match event {
        PendingHostEvent::SurfaceResized {
            surface_id,
            width_px,
            height_px,
        } => (surface_id, (width_px, height_px)),
        other => panic!("unexpected event {other:?}"),
    }
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// 처음 그린 크기와 같은 크기의 반복은 알리지 않고, 첫 변화는 바로 알린다.
#[test]
fn only_a_change_from_the_first_drawn_size_is_told() {
    let t = Instant::now();
    let mut sizes = SurfaceSizes::default();
    assert!(sizes.observe(1, (800, 600), t).is_none());
    assert!(sizes.observe(1, (800, 600), t + ms(1)).is_none());
    let told = sizes.observe(1, (700, 600), t + ms(2)).map(size);
    assert_eq!(told, Some((1, (700, 600))));
    assert!(sizes.observe(1, (700, 600), t + ms(500)).is_none());
    assert_eq!(sizes.next_due(), None);
}

/// 간격 안의 변화는 마지막 크기 하나만 남고, 더 그리지 않아도 간격이 끝나면 나온다.
#[test]
fn the_last_size_in_the_interval_comes_out_without_another_frame() {
    let t = Instant::now();
    let mut sizes = SurfaceSizes::default();
    sizes.observe(1, (800, 600), t);
    assert!(sizes.observe(1, (790, 600), t).is_some());
    for step in 1..=10u32 {
        let at = t + ms(u64::from(step) * 10);
        assert!(sizes.observe(1, (790 - step, 600), at).is_none());
    }
    assert_eq!(sizes.next_due(), Some(t + ms(150)));
    assert!(sizes.take_due(t + ms(149), |_| true).is_empty());
    let told: Vec<_> = sizes
        .take_due(t + ms(150), |_| true)
        .into_iter()
        .map(size)
        .collect();
    assert_eq!(told, [(1, (780, 600))]);
    assert_eq!(sizes.next_due(), None);
    assert!(sizes.take_due(t + ms(900), |_| true).is_empty());
}

/// 간격 안에 알린 크기로 되돌아오면 더 알리지 않는다.
#[test]
fn returning_to_the_told_size_leaves_nothing_to_tell() {
    let t = Instant::now();
    let mut sizes = SurfaceSizes::default();
    sizes.observe(1, (800, 600), t);
    sizes.observe(1, (700, 600), t);
    sizes.observe(1, (650, 600), t + ms(10));
    sizes.observe(1, (700, 600), t + ms(20));
    assert_eq!(sizes.next_due(), None);
    assert!(sizes.take_due(t + ms(400), |_| true).is_empty());
}

/// 끌기를 끝내면 미룬 크기가 바로 나오고, 새 끌기의 첫 변화도 간격을 기다리지 않는다.
#[test]
fn settling_tells_the_waiting_size_and_lets_the_next_change_lead() {
    let t = Instant::now();
    let mut sizes = SurfaceSizes::default();
    sizes.observe(1, (800, 600), t);
    sizes.observe(1, (700, 600), t);
    sizes.observe(1, (650, 600), t + ms(10));
    let told: Vec<_> = sizes
        .settle(t + ms(20), |_| true)
        .into_iter()
        .map(size)
        .collect();
    assert_eq!(told, [(1, (650, 600))]);
    assert!(sizes.settle(t + ms(21), |_| true).is_empty());
    let next = sizes.observe(1, (640, 600), t + ms(30)).map(size);
    assert_eq!(next, Some((1, (640, 600))));
}

/// surface마다 따로 줄이고, 사라진 surface의 미룬 크기는 버린다.
#[test]
fn surfaces_are_throttled_apart_and_gone_ones_are_dropped() {
    let t = Instant::now();
    let mut sizes = SurfaceSizes::default();
    for id in [1, 2] {
        sizes.observe(id, (800, 600), t);
        assert!(sizes.observe(id, (700, 600), t).is_some());
        sizes.observe(id, (600, 600), t + ms(10));
    }
    let told: Vec<_> = sizes
        .take_due(t + ms(150), |id| id == 2)
        .into_iter()
        .map(size)
        .collect();
    assert_eq!(told, [(2, (600, 600))]);
    assert_eq!(sizes.entries.len(), 1);
}

/// 다른 engine으로 옮긴 surface는 직전에 알린 크기와 미룬 크기를 그대로 가져간다.
#[test]
fn a_moved_surface_keeps_its_last_told_size() {
    let t = Instant::now();
    let (mut from, mut to) = (SurfaceSizes::default(), SurfaceSizes::default());
    from.observe(1, (800, 600), t);
    from.observe(1, (700, 600), t);
    from.observe(1, (650, 600), t + ms(10));
    from.transfer_to(&mut to, 1);
    assert!(from.entries.is_empty());
    assert_eq!(to.next_due(), Some(t + ms(150)));
    assert!(to.observe(1, (700, 600), t + ms(20)).is_none());
    assert!(to.take_due(t + ms(300), |_| true).is_empty());
    let told = to.observe(1, (500, 600), t + ms(400)).map(size);
    assert_eq!(told, Some((1, (500, 600))));
}
