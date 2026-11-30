#[cfg(test)]
mod tests {
    use crate::builtin_source::{
        BUILTIN_SRC, ID_PREFIX, PACKAGING_DOC, PACKAGING_TABLE_HEAD, backticked, builtin_tables,
        read, table_rows,
    };

    #[test]
    fn builtins_is_one_table_of_plugins() {
        let tables = builtin_tables();
        assert_eq!(
            tables.len(),
            1,
            "{BUILTIN_SRC} 의 BUILTINS 정의가 하나가 아니다: {tables:?}"
        );
        assert!(
            tables[0].len() >= 5,
            "BUILTINS가 비었거나 너무 작다. 파싱 범위를 확인한다: {:?}",
            tables[0]
        );
    }

    /// 같은 문서의 다른 표가 목록에 섞이지 않는지 확인한다.
    #[test]
    fn the_table_parser_reads_only_the_table_it_was_pointed_at() {
        let text = read(PACKAGING_DOC);
        let heads: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with('|') && !l.chars().all(|c| "|-: ".contains(c)))
            .collect();
        let other_heads = heads
            .iter()
            .filter(|l| **l != PACKAGING_TABLE_HEAD && l.matches('|').count() >= 3)
            .count();
        assert!(
            other_heads > 0,
            "{PACKAGING_DOC}에 비교할 다른 표가 없어 표 선택 범위를 확인할 수 없다"
        );
        let rows = table_rows(PACKAGING_DOC, PACKAGING_TABLE_HEAD);
        assert!(
            rows.iter().all(|r| r.len() == 2),
            "번들 목록 표는 2 열인데 다른 열 수의 행이 섞였다 — 표 경계를 넘어 읽었다: {rows:?}"
        );
        assert!(
            rows.iter().all(|r| backticked(&r[1])
                .first()
                .is_some_and(|t| t.starts_with(ID_PREFIX))),
            "표 밖의 행을 읽었다: {rows:?}"
        );
    }
}
