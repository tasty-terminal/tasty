//! headless 의 연결: 플러그인 pump(`boot::headless_plugins::pump_plugins`) 앞뒤에 기록을 꺼내 그 엔진의 설정에 맞춘다.

use super::{any_change, apply, conform_records};
use crate::app::App;
use crate::runtime::engine::engine_access::EngineMut;

/// 쌓인 기동 기록을 꺼내 엔진 설정에 맞춘 키를 합치고 저장을 넣는다. 저장 결과는 이 회차에 정산한다.
pub(crate) fn conform_headless(app: &mut App, engine: &mut EngineMut<'_>) {
    let Some(mgr) = app.plugin_manager.as_mut() else {
        return;
    };
    if !mgr.has_start_records() {
        return;
    }
    let conformed = conform_records(
        mgr.take_start_records(),
        &engine.runtime.settings.plugin_settings,
    );
    app.services.plugin_settings_notices.started(&conformed);
    if !any_change(&conformed) {
        return;
    }
    app.services
        .settings_saves_mut()
        .seed_plugin_baseline(&engine.runtime.settings.plugin_settings);
    apply(&mut engine.runtime.settings.plugin_settings, &conformed);
    app.services
        .submit_settings_save(engine.runtime.settings.clone(), None, None);
    crate::intent::headless::settle_settings_saves(&mut app.services);
}
