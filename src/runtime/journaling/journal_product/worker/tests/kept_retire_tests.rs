//! engine 없는 보관 레이아웃 은퇴는 그 stream을 지금 engine이 쓰거나 요약을 읽을 수 없으면 기록 전에
//! 거절한다.
use super::*;
use crate::runtime::journaling::layout_stream::{DisplayId, LayoutStream};

fn executor(home: &std::path::Path) -> Executor<StructureDecider> {
    Executor::open(
        StructureDecider::default(),
        identity::open(home, None).unwrap(),
    )
    .unwrap()
}

/// 디스플레이 레이아웃을 연다. 앱이 첫 워크스페이스를 만들기 전이라 워크스페이스가 없다.
fn open_display(executor: &Executor<StructureDecider>, home: &std::path::Path, id: u32) -> u64 {
    let result = handle_work(
        executor,
        home,
        &mut HashMap::new(),
        1,
        Work::OpenEngine {
            selection: crate::runtime::journaling::journal_product::EngineSelection::Display {
                id: DisplayId(id),
                resume: false,
            },
            normal_category_name: "General".into(),
            surface_floor: crate::runtime::journaling::journal_product::SurfaceFloor::Fixed(0),
        },
    )
    .unwrap();
    let ResultValue::Bound(bound) = result else {
        panic!("display layout did not open");
    };
    bound.binding.incarnation
}

fn retire_kept(
    executor: &Executor<StructureDecider>,
    home: &std::path::Path,
    stream: &str,
    incarnation: u64,
) -> ResultValue {
    handle_work(
        executor,
        home,
        &mut HashMap::new(),
        2,
        Work::RetireKeptLayout {
            stream: stream.into(),
            incarnation,
        },
    )
    .unwrap()
}

fn retired(executor: &Executor<StructureDecider>, stream: &str) -> bool {
    executor
        .with_state(|models| models.stream(stream).engine_retired)
        .unwrap()
}

#[test]
fn ownerless_retire_refuses_a_stream_bound_in_this_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let executor = executor(dir.path());
    let incarnation = open_display(&executor, dir.path(), 4);
    let stream = LayoutStream::Display(DisplayId(4)).stream_name();

    let result = retire_kept(&executor, dir.path(), &stream, incarnation);

    let ResultValue::RetirementRefused(reason) = result else {
        panic!("a bound layout was retired without its engine");
    };
    assert!(reason.contains("bound"), "{reason}");
    assert!(!retired(&executor, &stream));
}

#[test]
fn ownerless_retire_never_touches_damaged_stream() {
    let dir = tempfile::tempdir().unwrap();
    let stream = LayoutStream::Display(DisplayId(4)).stream_name();
    let incarnation = {
        let executor = executor(dir.path());
        open_display(&executor, dir.path(), 4)
    };
    // 다음 실행. 워크스페이스가 없는 디스플레이 stream은 요약을 읽지 못해 앱이 손상으로 둔 항목이다.
    let executor = executor(dir.path());

    let result = retire_kept(&executor, dir.path(), &stream, incarnation);

    let ResultValue::RetirementRefused(reason) = result else {
        panic!("a layout whose summary cannot be read was retired");
    };
    assert!(reason.contains("summary"), "{reason}");
    assert!(!retired(&executor, &stream));
}

#[test]
fn listing_rejects_a_changed_incarnation_or_revision_without_binding_a_new_engine() {
    let dir = tempfile::tempdir().unwrap();
    let executor = executor(dir.path());
    let layout = LayoutStream::Display(DisplayId(7));
    let incarnation = open_display(&executor, dir.path(), 7);
    let snapshot = || {
        executor
            .with_state(|models| models.stream(&layout.stream_name()))
            .unwrap()
    };
    let before = snapshot();
    let read = |incarnation, revision| {
        handle_work(
            &executor,
            dir.path(),
            &mut HashMap::new(),
            2,
            Work::ReadLayoutTrees(vec![
                crate::runtime::journaling::journal_product::LayoutCut {
                    layout,
                    incarnation,
                    revision,
                },
            ]),
        )
        .unwrap()
    };
    assert!(matches!(
        read(incarnation + 1, before.applied.revision),
        ResultValue::LayoutTrees(None)
    ));
    assert!(matches!(
        read(incarnation, Some(u64::MAX)),
        ResultValue::LayoutTrees(None)
    ));
    assert!(
        matches!(read(incarnation,before.applied.revision),ResultValue::LayoutTrees(Some(rows)) if rows.len()==1 && rows[0].1.is_empty())
    );
    assert_eq!(snapshot(), before);
}
