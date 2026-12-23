//! 허브의 전달. 받은 구성 요청을 자기 머신 목록의 머신에 다시 보내고, 돌아온 응답을 고치지 않고 올린다.

use std::time::{Duration, Instant};

use tasty_network_nodes::{ConfigureRequest, LinkReport, forward};

use crate::NetworkNodes;
use crate::fanout::Deadlines;

impl NetworkNodes {
    /// 허브가 받은 요청을 하위에 넘기고 머신마다의 연결선을 돌려준다. 받은 `depth`가 0이면 접속하지
    /// 않고 연결선도 싣지 않는다. `received`는 요청을 받은 때다. 머신 목록을 읽지 못했으면 `None`이다.
    /// 빈 목록과 다르다. 요청의 `only`가 있으면 목록에서 그 이름의 머신에만 보낸다.
    ///
    /// 하위에는 자기 `remaining_ms`에서 여유를 뺀 값을 준다. 여유의 절반은 하위의 응답이 돌아오는 데,
    /// 나머지 절반은 모은 응답을 묶어 올리는 데 쓴다. 하위가 시한을 넘겨도 이 허브의 응답은 상위의 시한
    /// 안에 나간다.
    pub(crate) fn forward(
        &self,
        request: &ConfigureRequest,
        me: &str,
        received: Instant,
    ) -> Option<Vec<LinkReport>> {
        let Some(below) = forward::below(request, me) else {
            return Some(Vec::new());
        };
        let margin = forward::margin_ms(request.remaining_ms);
        let deadlines = Deadlines {
            answer: received + Duration::from_millis(below.remaining_ms),
            collect: received + Duration::from_millis(below.remaining_ms + margin / 2),
        };
        let sent = self
            .dir()
            .and_then(|dir| self.send_to_all(&dir, &below, deadlines, request.only.as_deref()));
        match sent {
            Ok(reports) => Some(reports),
            Err(refusal) => {
                // 머신 목록을 읽지 못한 허브는 아래를 모른다. 목록이 빈 것과 구분해 답한다.
                tracing::warn!(
                    reason = refusal.reason,
                    "{}; the hub answers that it could not read its machine list",
                    refusal.message
                );
                None
            }
        }
    }
}
