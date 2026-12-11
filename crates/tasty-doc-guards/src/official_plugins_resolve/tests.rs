//! 해석기의 걸러내기·적격 조건 1~8·하한 시험. 각 사례는 다른 사유로 검출돼야 한다.

use super::*;

const COMMIT: &str = "8c2180e0ac63e24756e1e498ad1bf8043bb6385e";
const TREE: &str = "06bada4c7459a837904e9a5d99edb816c18d1739";
const OLD_TREE: &str = "37251c43b1d13d12fb6d4c81f3589ace67a0ac12";

/// BUILTINS 셋: a·b는 번들, s는 BUILTINS 안의 따로 받는 항목(agent-stream 꼴). x는 BUILTINS 밖(pi 꼴).
fn host() -> Host {
    Host {
        repository: DEFAULT_REPOSITORY.to_string(),
        contract: HostContract {
            host_api_version: "1".into(),
            protocol_version: "0.2.16".into(),
            manifest_version: 1,
            epaint_version: "0.31.1".into(),
        },
        epaint_tree: TREE.into(),
        builtins: ["com.tasty.a", "com.tasty.b", "com.tasty.s"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        floor: BTreeMap::new(),
    }
}

fn release_block(tag: &str, repo: &str, tree: &str) -> String {
    format!(
        "schema = 1\n\n[release]\nrepository = \"{repo}\"\ntag = \"{tag}\"\ncommit = \"{COMMIT}\"\n\
         tasty_rev = \"a7972f360c46a019afafcc1945e7a58cd527835a\"\nhost_api_version = \"1\"\n\
         protocol_version = \"0.2.16\"\nmanifest_version = 1\nepaint_version = \"0.31.1\"\n\
         epaint_patch_tree = \"{tree}\"\n"
    )
}

fn plugin(id: &str, version: &str, bundle: &str) -> String {
    format!("\n[[plugin]]\nid = \"{id}\"\nversion = \"{version}\"\nbundle = {bundle}\n")
}

/// 정상 메타: a·b 번들, s 따로 받음, x(BUILTINS 밖) bundle = true(v0.1.5의 pi 꼴).
fn meta(tag: &str) -> String {
    let mut m = release_block(tag, DEFAULT_REPOSITORY, TREE);
    m.push_str(&plugin("com.tasty.a", "0.2.0", "true"));
    m.push_str(&plugin("com.tasty.b", "0.3.0", "true"));
    m.push_str(&plugin("com.tasty.s", "0.1.0", "false"));
    m.push_str(&plugin("com.tasty.x", "0.4.0", "true"));
    m
}

fn sha(id: &str, platform: &str) -> String {
    crate::sha256::sha256_hex(format!("{id}-{platform}").as_bytes())
}

const ROWS: [(&str, &str); 4] = [
    ("com.tasty.a", "0.2.0"),
    ("com.tasty.b", "0.3.0"),
    ("com.tasty.s", "0.1.0"),
    ("com.tasty.x", "0.4.0"),
];

fn files(tag: &str) -> CandidateFiles {
    let mut assets = BTreeMap::new();
    let mut tsvs = BTreeMap::new();
    assets.insert("release-meta.toml".to_string(), "sha256:00".to_string());
    for p in PLATFORMS {
        let mut t = format!("{TSV_HEADER}\n");
        for (id, v) in ROWS {
            let file = crate::official_plugins::artifact_file(id, v, p);
            t.push_str(&format!("{id}\t{v}\t{p}\t{file}\t{}\n", sha(id, p)));
            assets.insert(file, format!("sha256:{}", sha(id, p)));
        }
        assets.insert(format!("plugins-{p}.tsv"), "sha256:00".to_string());
        tsvs.insert(p.to_string(), t.into_bytes());
    }
    CandidateFiles {
        assets,
        tag_commit: COMMIT.to_string(),
        meta: text(meta(tag)),
        tsvs,
    }
}

/// 문자열 메타를 받은 바이트로.
fn text(s: String) -> Option<Vec<u8>> {
    Some(s.into_bytes())
}

/// 한 플랫폼 TSV를 문자열로 고친다.
fn edit_tsv(f: &mut CandidateFiles, p: &str, edit: impl FnOnce(&str) -> String) {
    let t = f.tsvs.get_mut(p).expect("tsv");
    *t = edit(std::str::from_utf8(t).expect("utf-8 tsv")).into_bytes();
}

/// 모든 플랫폼 TSV를 문자열로 고친다.
fn edit_tsvs(f: &mut CandidateFiles, edit: impl Fn(&str) -> String) {
    for p in PLATFORMS {
        edit_tsv(f, p, &edit);
    }
}

fn condition(v: &Verdict) -> (&'static str, String) {
    match v {
        Verdict::Ok(_) => ("ok", String::new()),
        Verdict::Ineligible { condition, reason } => (condition, reason.clone()),
    }
}

fn assert_ineligible(v: &Verdict, cond: &str, needle: &str) {
    let (c, r) = condition(v);
    assert_eq!(c, cond, "{r}");
    assert!(r.contains(needle), "{needle} not in {r}");
}

fn bundled_ids(v: &Verdict) -> Vec<String> {
    match v {
        Verdict::Ok(lock) => lock.plugins.iter().map(|p| p.id.clone()).collect(),
        other => panic!("not ok: {other:?}"),
    }
}

#[test]
fn a_good_release_resolves_to_the_bundled_builtins_only() {
    let v = judge("v0.1.6", &files("v0.1.6"), &host());
    assert_eq!(bundled_ids(&v), ["com.tasty.a", "com.tasty.b"]);
    let Verdict::Ok(lock) = v else { unreachable!() };
    assert!(
        lock.plugins
            .iter()
            .all(|p| p.bundle && p.artifacts.len() == 5)
    );
    assert!(check(&lock).is_empty());
}

#[test]
fn condition_1_needs_the_meta_and_five_tsvs_in_the_asset_list() {
    let mut f = files("v0.1.6");
    f.assets.remove("plugins-windows-arm64.tsv");
    assert_ineligible(
        &judge("v0.1.6", &f, &host()),
        "1",
        "plugins-windows-arm64.tsv",
    );
    let mut f = files("v0.1.6");
    f.assets.remove("release-meta.toml");
    f.meta = None;
    assert_ineligible(&judge("v0.1.6", &f, &host()), "1", "release-meta.toml");
}

#[test]
fn condition_2_needs_the_release_repository_and_tag() {
    let mut f = files("v0.1.2");
    f.meta = text(meta("v0.1.2").replace(DEFAULT_REPOSITORY, "zilhak/tasty-official-plugins"));
    assert_ineligible(
        &judge("v0.1.2", &f, &host()),
        "2",
        "zilhak/tasty-official-plugins",
    );
    let f = files("v0.1.6");
    assert_ineligible(&judge("v0.1.7", &f, &host()), "2", "v0.1.7");
}

#[test]
fn condition_3_needs_every_builtin_in_the_meta() {
    let mut f = files("v0.1.6");
    f.meta = text(meta("v0.1.6").replace(&plugin("com.tasty.s", "0.1.0", "false"), ""));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "3", "com.tasty.s");
}

#[test]
fn condition_5_checks_rows_of_bundled_ids() {
    // 번들 대상 행이 한 플랫폼에서 빠짐.
    let mut f = files("v0.1.6");
    edit_tsv(&mut f, "linux-arm64", |t| {
        t.lines()
            .filter(|l| !l.starts_with("com.tasty.b\t"))
            .map(|l| format!("{l}\n"))
            .collect()
    });
    assert_ineligible(&judge("v0.1.6", &f, &host()), "5", "com.tasty.b");
    // 번들 대상 행의 판이 메타와 다름.
    let mut f = files("v0.1.6");
    edit_tsv(&mut f, "macos-arm64", |t| {
        t.replace("com.tasty.a\t0.2.0", "com.tasty.a\t0.2.1")
    });
    assert_ineligible(&judge("v0.1.6", &f, &host()), "5", "0.2.1");
    // 번들 대상 행이 두 번.
    let mut f = files("v0.1.6");
    edit_tsv(&mut f, "linux-x64", |t| {
        let row = t
            .lines()
            .find(|l| l.starts_with("com.tasty.a\t"))
            .expect("row");
        format!("{t}{row}\n")
    });
    assert_ineligible(&judge("v0.1.6", &f, &host()), "5", "두 번");
    // 파일 이름이 계산 규칙과 다름.
    let mut f = files("v0.1.6");
    edit_tsv(&mut f, "linux-x64", |t| {
        t.replace("com.tasty.b-0.3.0-linux-x64.tar.gz", "../b.tar.gz")
    });
    assert_ineligible(&judge("v0.1.6", &f, &host()), "5", "file이");
}

#[test]
fn condition_6_needs_digests_and_the_tag_commit() {
    let mut f = files("v0.1.6");
    f.assets.insert(
        "com.tasty.a-0.2.0-windows-x64.tar.gz".into(),
        format!("sha256:{}", "f".repeat(64)),
    );
    assert_ineligible(&judge("v0.1.6", &f, &host()), "6", "digest");
    let mut f = files("v0.1.6");
    f.assets.remove("com.tasty.b-0.3.0-linux-arm64.tar.gz");
    assert_ineligible(&judge("v0.1.6", &f, &host()), "6", "자산 명부에");
    let mut f = files("v0.1.6");
    f.tag_commit = "0".repeat(40);
    assert_ineligible(&judge("v0.1.6", &f, &host()), "6", "태그 커밋");
    // 따로 받는 항목의 자산은 보지 않는다.
    let mut f = files("v0.1.6");
    f.assets.remove("com.tasty.s-0.1.0-linux-x64.tar.gz");
    f.assets.remove("com.tasty.x-0.4.0-linux-x64.tar.gz");
    assert_eq!(condition(&judge("v0.1.6", &f, &host())).0, "ok");
}

#[test]
fn conditions_7_and_8_compare_the_contract() {
    let mut h = host();
    h.contract.protocol_version = "0.2.17".into();
    assert_ineligible(
        &judge("v0.1.6", &files("v0.1.6"), &h),
        "7",
        "protocol_version",
    );
    let mut f = files("v0.1.4");
    f.meta = text(meta("v0.1.4").replace(TREE, OLD_TREE));
    assert_ineligible(&judge("v0.1.4", &f, &host()), "8", OLD_TREE);
}

#[test]
fn the_floor_refuses_a_lower_bundled_version() {
    let mut h = host();
    h.floor.insert("com.tasty.b".into(), "0.3.1".into());
    assert_ineligible(&judge("v0.1.6", &files("v0.1.6"), &h), "floor", "0.3.1");
    // 같은 판은 내용 동기화라 통과, 따로 받는 id의 하한은 보지 않는다.
    let mut h = host();
    h.floor.insert("com.tasty.b".into(), "0.3.0".into());
    h.floor.insert("com.tasty.s".into(), "9.0.0".into());
    assert_eq!(condition(&judge("v0.1.6", &files("v0.1.6"), &h)).0, "ok");
    // 숫자로 비교한다(문자열이면 0.10.0 < 0.9.0).
    let mut h = host();
    h.floor.insert("com.tasty.a".into(), "0.10.0".into());
    assert_ineligible(&judge("v0.1.6", &files("v0.1.6"), &h), "floor", "0.10.0");
}

#[test]
fn an_empty_bundled_set_is_ineligible() {
    let mut f = files("v0.1.6");
    f.meta = text(
        meta("v0.1.6")
            .replace(
                &plugin("com.tasty.a", "0.2.0", "true"),
                &plugin("com.tasty.a", "0.2.0", "false"),
            )
            .replace(
                &plugin("com.tasty.b", "0.3.0", "true"),
                &plugin("com.tasty.b", "0.3.0", "false"),
            ),
    );
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "번들 집합이 비었다");
}

// 걸러내기(1.3): 제외가 확정된 id는 남은 검사를 하지 않고, 번들 대상과 판정 불가만 막는다.

#[test]
fn filtering_ignores_whatever_an_id_outside_builtins_carries() {
    let mut f = files("v0.1.6");
    let x = plugin("com.tasty.x", "0.4.0", "true");
    // 키 누락·중복 표·모르는 키·배열 값.
    f.meta = text(meta("v0.1.6").replace(
        &x,
        "\n[[plugin]]\nid = \"com.tasty.x\"\nlist = [1, 2]\n\n[[plugin]]\nid = \"com.tasty.x\"\nversion = \"bad\"\nbundle = \"maybe\"\n",
    ));
    // 잘못된 TSV 값, 탭 없이 id만 있는 행.
    edit_tsvs(&mut f, |t| {
        t.replace("com.tasty.x\t0.4.0", "com.tasty.x\tnot-a-version\textra") + "com.tasty.x\n"
    });
    // 제외 id 행의 나머지 바이트가 UTF-8이 아니어도 보지 않는다.
    for t in f.tsvs.values_mut() {
        t.extend_from_slice(b"com.tasty.x\t\xff\xfe\t\x80\n");
    }
    assert_eq!(
        bundled_ids(&judge("v0.1.6", &f, &host())),
        ["com.tasty.a", "com.tasty.b"]
    );
}

#[test]
fn filtering_skips_an_unbundled_builtin_even_when_broken() {
    let mut f = files("v0.1.6");
    // agent-stream 꼴: 표 둘 모두 false, 판·TSV 손상.
    f.meta = text(meta("v0.1.6").replace(
        &plugin("com.tasty.s", "0.1.0", "false"),
        "\n[[plugin]]\nid = \"com.tasty.s\"\nversion = \"x\"\nbundle = false\n\n[[plugin]]\nid = \"com.tasty.s\"\nbundle = false\nweird = 1\n",
    ));
    edit_tsvs(&mut f, |t| {
        t.replace("com.tasty.s\t0.1.0", "com.tasty.s\t9")
    });
    for t in f.tsvs.values_mut() {
        t.extend_from_slice(b"com.tasty.s\t\xc3\x28\n");
    }
    assert_eq!(
        bundled_ids(&judge("v0.1.6", &f, &host())),
        ["com.tasty.a", "com.tasty.b"]
    );
}

#[test]
fn filtering_refuses_an_undecidable_builtin() {
    // bundle 누락: 기본값을 적용하지 않는다(agent-stream 한 줄이 빠진 메타가 번들 대상이 되지 않는다).
    let mut f = files("v0.1.6");
    f.meta = text(meta("v0.1.6").replace(
        &plugin("com.tasty.s", "0.1.0", "false"),
        "\n[[plugin]]\nid = \"com.tasty.s\"\nversion = \"0.1.0\"\n",
    ));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "번들 판정 불가");
    // 비불리언.
    let mut f = files("v0.1.6");
    f.meta = text(meta("v0.1.6").replace(
        &plugin("com.tasty.s", "0.1.0", "false"),
        &plugin("com.tasty.s", "0.1.0", "\"false\""),
    ));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "번들 판정 불가");
    // 표 사이 충돌.
    let mut f = files("v0.1.6");
    f.meta = text(format!(
        "{}{}",
        meta("v0.1.6"),
        plugin("com.tasty.s", "0.1.0", "true")
    ));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "번들 판정 충돌");
    // 번들 대상 표 중복.
    let mut f = files("v0.1.6");
    f.meta = text(format!(
        "{}{}",
        meta("v0.1.6"),
        plugin("com.tasty.a", "0.2.0", "true")
    ));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "번들 항목 중복");
    // 번들 대상의 모르는 키, 잘못된 판.
    let mut f = files("v0.1.6");
    f.meta = text(meta("v0.1.6").replace(
        "id = \"com.tasty.a\"\nversion = \"0.2.0\"",
        "id = \"com.tasty.a\"\nversion = \"0.2\"",
    ));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "MAJOR.MINOR.PATCH");
}

#[test]
fn filtering_refuses_an_unidentifiable_table_or_row() {
    let mut f = files("v0.1.6");
    f.meta = text(format!(
        "{}\n[[plugin]]\nversion = \"1.0.0\"\n",
        meta("v0.1.6")
    ));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "id 식별 불가");
    let mut f = files("v0.1.6");
    f.meta = text(format!("{}\n[[plugin]]\nid = 3\n", meta("v0.1.6")));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "id 식별 불가");
    let mut f = files("v0.1.6");
    f.tsvs
        .get_mut("windows-x64")
        .expect("tsv")
        .extend_from_slice(b"\tx\ty\n");
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "TSV 행 id 식별 불가");
    // id 자리가 UTF-8이 아니면 어느 id인지 모른다.
    let mut f = files("v0.1.6");
    f.tsvs
        .get_mut("windows-x64")
        .expect("tsv")
        .extend_from_slice(b"com.tasty.\xff\tx\n");
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "TSV 행 id 식별 불가");
    let mut f = files("v0.1.6");
    f.meta = text(format!("{}\nthis is not toml\n", meta("v0.1.6")));
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "메타 판독 불가");
    // 받은 메타 바이트가 UTF-8이 아니면 판독 불가다(환경 오류가 아니다).
    let mut f = files("v0.1.6");
    f.meta
        .as_mut()
        .expect("meta")
        .extend_from_slice(b"# \xff\n");
    assert_ineligible(&judge("v0.1.6", &f, &host()), "4", "메타 판독 불가");
}

#[test]
fn a_bundled_row_that_is_not_utf8_is_a_candidate_defect() {
    let mut f = files("v0.1.6");
    edit_tsv(&mut f, "linux-x64", |t| {
        t.lines()
            .filter(|l| !l.starts_with("com.tasty.a\t"))
            .map(|l| format!("{l}\n"))
            .collect()
    });
    f.tsvs
        .get_mut("linux-x64")
        .expect("tsv")
        .extend_from_slice(b"com.tasty.a\t0.2.0\tlinux-x64\t\xff.tar.gz\t00\n");
    assert_ineligible(&judge("v0.1.6", &f, &host()), "5", "UTF-8");
}

#[test]
fn tags_sort_by_number_and_drafts_and_other_names_are_not_candidates() {
    let list = parse_release_list(
        "v0.1.9\tfalse\ttrue\nv0.1.10\tfalse\tfalse\nv0.2.0\ttrue\tfalse\nv01.2.3\tfalse\tfalse\n\
         v1.2\tfalse\tfalse\nnightly\tfalse\ttrue\nv0.1.8\tfalse\ttrue\n",
    )
    .expect("list");
    assert_eq!(candidate_order(&list), ["v0.1.10", "v0.1.9", "v0.1.8"]);
    assert!(parse_release_list("v0.1.0\tno\tfalse\n").is_err());
    assert!(parse_release_list("v0.1.0\tfalse\n").is_err());
}

fn listed(tag: &str, draft: bool, prerelease: bool) -> ListedRelease {
    ListedRelease {
        tag: tag.into(),
        draft,
        prerelease,
    }
}

#[test]
fn floor_sources_follow_the_previous_public_formal_release() {
    let legacy = [
        listed("v0.14.2", false, false),
        listed("v0.15.1", false, false),
        listed("v0.15.0", false, false),
        listed("v0.15.2", true, false),
        listed("v0.15.9", false, true),
    ];
    assert_eq!(
        floor_sources(&legacy, "0.15.2").expect("sources"),
        FloorSources::Legacy(vec!["v0.14.2".into(), "v0.15.0".into(), "v0.15.1".into()])
    );
    let after = [
        listed("v0.15.1", false, false),
        listed("v0.15.2", false, false),
        listed("v0.15.3", true, false),
    ];
    assert_eq!(
        floor_sources(&after, "0.15.3").expect("sources"),
        FloorSources::Resolution("v0.15.2".into())
    );
    // 같은 판은 이 태그라 뺀다.
    assert_eq!(
        floor_sources(&after, "0.15.2").expect("sources"),
        FloorSources::Legacy(vec!["v0.15.1".into()])
    );
    assert_eq!(
        floor_sources(&[], "0.15.2").expect("sources"),
        FloorSources::None
    );
    // 위쪽 공개 정식 판이 있으면 역순 게시라 실패한다.
    let upper = [
        listed("v0.16.0", false, false),
        listed("v0.15.2", false, false),
    ];
    let e = floor_sources(&upper, "0.15.3").expect_err("upper");
    assert!(
        e.contains("역순 게시 미지원") && e.contains("v0.16.0"),
        "{e}"
    );
    assert!(floor_sources(&upper, "0.15").is_err());
}

#[test]
fn the_cumulative_floor_keeps_an_id_that_left_the_bundle() {
    // v0.14.x가 b 0.5.0을 번들했고 v0.15.0은 b를 빼고 a만, v0.15.1이 a를 올렸다.
    let mut floor = BTreeMap::new();
    let lock = |entries: &[(&str, &str, bool)]| Lock {
        schema: 1,
        release: crate::official_plugins::parse_release_meta(&meta("v0.1.6"))
            .expect("meta")
            .release,
        plugins: entries
            .iter()
            .map(|(id, v, b)| Plugin {
                id: id.to_string(),
                version: v.to_string(),
                bundle: *b,
                artifacts: Vec::new(),
            })
            .collect(),
    };
    merge_floor(
        &mut floor,
        &lock(&[
            ("com.tasty.b", "0.5.0", true),
            ("com.tasty.a", "0.1.0", true),
        ]),
    );
    merge_floor(
        &mut floor,
        &lock(&[
            ("com.tasty.a", "0.1.0", true),
            ("com.tasty.b", "0.9.0", false),
        ]),
    );
    merge_floor(&mut floor, &lock(&[("com.tasty.a", "0.0.9", true)]));
    assert_eq!(floor.get("com.tasty.b").map(String::as_str), Some("0.5.0"));
    assert_eq!(floor.get("com.tasty.a").map(String::as_str), Some("0.1.0"));
    // 돌아온 b가 그 아래면 부적격(id별 판 역행).
    let mut h = host();
    h.floor = floor;
    h.floor.insert("com.tasty.b".into(), "0.5.0".into());
    assert_ineligible(
        &judge("v0.1.6", &files("v0.1.6"), &h),
        "floor",
        "com.tasty.b 0.3.0",
    );
}

#[test]
fn the_resolution_floor_reader_needs_its_header_and_well_formed_lines() {
    let ok =
        "resolution\t1\nselected\tv0.1.6\nfloor\tcom.tasty.a\t0.2.0\nfloor\tcom.tasty.b\t0.3.0\n";
    let floor = floor_from_resolution(ok).expect("floor");
    assert_eq!(floor.len(), 2);
    assert!(floor_from_resolution("floor\tcom.tasty.a\t0.2.0\n").is_err());
    // 머리 줄만 남은(잘린) 기록은 빈 하한이 아니라 결함이다.
    assert!(floor_from_resolution("resolution\t1\n").is_err());
    assert!(floor_from_resolution("resolution\t1\nselected\tv0.1.6\n").is_err());
    assert!(floor_from_resolution("resolution\t1\nfloor\tcom.tasty.a\n").is_err());
    assert!(floor_from_resolution("resolution\t1\nfloor\tcom.tasty.a\t0.2\n").is_err());
    assert!(
        floor_from_resolution(
            "resolution\t1\nfloor\tcom.tasty.a\t0.2.0\nfloor\tcom.tasty.a\t0.3.0\n"
        )
        .is_err()
    );
}

#[test]
fn version_readers_take_only_plain_numbers() {
    assert_eq!(release_tag_version("v0.15.2"), Some((0, 15, 2)));
    for bad in [
        "0.15.2",
        "v0.15",
        "v0.015.2",
        "v0.15.2-rc1",
        "v0.15.2 ",
        "v-1.0.0",
    ] {
        assert_eq!(release_tag_version(bad), None, "{bad}");
    }
}
