//! 구조 journal 모델과 CoreState 사이의 변환 한 쌍: 확정 사실을 live 트리에 적용하는 `projection`과 두 쪽을 같은 정규 표현으로 비교하는 `canonical`.

pub mod canonical;
pub mod projection;
