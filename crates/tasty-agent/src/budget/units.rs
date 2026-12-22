//! 요구량·예산 값의 문자열 형식과 장부 단위(밀리코어·MiB) 변환.
//!
//! CPU 는 정수·소수 코어(`"2"`, `"0.5"`) 또는 `<정수>m`, 메모리는 접미사 `Ki`·`Mi`·`Gi`·`Ti`
//! (1024 기반)가 붙은 정수나 접미사 없는 바이트 정수다. 요구량은 올림(예약이 모자라지 않게),
//! 예산은 내림(예산이 실제보다 커지지 않게)으로 바꾼다.

use serde::{Deserialize, Serialize};

/// CPU 값 하나의 상한(1,000 코어).
pub const MAX_CPU_MILLIS: u32 = 1_000_000;
/// 메모리 값 하나의 상한(MiB).
pub const MAX_MEMORY_MIB: u32 = u32::MAX;

const MIB: u128 = 1024 * 1024;

/// 장부 단위로 바꿀 때 나누어떨어지지 않는 나머지를 어느 쪽으로 보내는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rounding {
    /// 요구량: 예약이 모자라지 않게 올린다.
    Up,
    /// 예산: 예산이 실제보다 커지지 않게 내린다.
    Down,
}

/// 이름 붙인 한도의 양(이름 → 양). 머신에서는 그 이름으로 동시에 쓸 수 있는 전체 양이고, 요청에서는
/// 쓰는 양이다.
pub type Limits = std::collections::BTreeMap<String, u32>;

/// CPU·메모리 양. 장부 안의 단위는 밀리코어와 MiB 다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Amount {
    pub cpu_millis: u32,
    pub memory_mib: u32,
}

impl Amount {
    pub fn is_zero(&self) -> bool {
        self.cpu_millis == 0 && self.memory_mib == 0
    }
}

/// 장비 예산. 축마다 `None` 이면 그 축은 제한이 없다(기본).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millis: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<u32>,
}

impl Budget {
    /// 두 축 모두 제한이 없다. 이때 대기열 요청은 바로 승인된다.
    pub fn is_unlimited(&self) -> bool {
        self.cpu_millis.is_none() && self.memory_mib.is_none()
    }

    /// 제한 있는 축 가운데 `amount` 가 예산 전체보다 큰 축이 있다(`no_candidate`).
    pub fn exceeded_by(&self, amount: Amount) -> bool {
        self.cpu_millis.is_some_and(|c| amount.cpu_millis > c)
            || self.memory_mib.is_some_and(|m| amount.memory_mib > m)
    }
}

/// CPU 값을 밀리코어로 바꾼다. 0 보다 크고 1m 보다 작은 값과 상한을 넘는 값은 거절한다.
pub fn parse_cpu(text: &str, rounding: Rounding) -> Result<u32, String> {
    let t = text.trim();
    let invalid =
        || format!("cpu {text:?}: expected cores (\"2\", \"0.5\") or millicores (\"500m\")");
    let above = || format!("cpu {text:?}: above {MAX_CPU_MILLIS}m");
    // 0 이 아닌 자리가 있는가. 내림으로 0 이 된 양수도 1m 미만으로 거절하려고 따로 센다.
    let positive = t.bytes().any(|b| b.is_ascii_digit() && b != b'0');
    // 밀리코어의 천분의 일 단위(마이크로코어)로 정확히 센 뒤 반올림 방향을 정한다.
    // (마이크로코어 내림 값, 그 아래 자리에 0 이 아닌 수가 있는가)
    let (micro, below): (u128, bool) = if let Some(m) = t.strip_suffix('m') {
        if m.is_empty() || !m.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        // 숫자만 있는데 읽히지 않으면 u128 보다 크다.
        let micro = m
            .parse::<u128>()
            .map_err(|_| above())?
            .checked_mul(1000)
            .ok_or_else(above)?;
        (micro, false)
    } else {
        let (int, frac) = t.split_once('.').unwrap_or((t, ""));
        if int.is_empty() && frac.is_empty()
            || !int.bytes().all(|b| b.is_ascii_digit())
            || !frac.bytes().all(|b| b.is_ascii_digit())
            || t.ends_with('.')
        {
            return Err(invalid());
        }
        let whole = if int.is_empty() {
            0
        } else {
            int.parse::<u128>().map_err(|_| above())?
        };
        // 소수부는 마이크로코어(6자리)까지 정확히 보고, 그보다 아래 자리는 0 이 아닌지만 본다.
        let (head, tail) = frac.split_at(frac.len().min(6));
        let mut digits = head.to_string();
        while digits.len() < 6 {
            digits.push('0');
        }
        let frac_micro = digits.parse::<u128>().map_err(|_| invalid())?;
        let below = tail.bytes().any(|b| b != b'0');
        let value = whole
            .checked_mul(1_000_000)
            .and_then(|v| v.checked_add(frac_micro))
            .ok_or_else(above)?;
        (value, below)
    };
    // 1m 미만 판정은 올림 전 값으로 한다(0.000999999 가 올림으로 1m 이 되지 않게).
    if positive && micro < 1000 {
        return Err(format!("cpu {text:?}: smaller than 1m"));
    }
    let micro = if below && rounding == Rounding::Up {
        micro.checked_add(1).ok_or_else(above)?
    } else {
        micro
    };
    let millis = match rounding {
        Rounding::Up => micro.div_ceil(1000),
        Rounding::Down => micro / 1000,
    };
    if millis > u128::from(MAX_CPU_MILLIS) {
        return Err(above());
    }
    Ok(millis as u32)
}

/// 메모리 값을 MiB 로 바꾼다. 상한을 넘는 값은 거절한다.
pub fn parse_memory(text: &str, rounding: Rounding) -> Result<u32, String> {
    let t = text.trim();
    let invalid =
        || format!("memory {text:?}: expected an integer with Ki, Mi, Gi or Ti, or plain bytes");
    let (digits, unit): (&str, u128) = [
        ("Ki", 1u128 << 10),
        ("Mi", 1 << 20),
        ("Gi", 1 << 30),
        ("Ti", 1 << 40),
    ]
    .into_iter()
    .find_map(|(suffix, unit)| t.strip_suffix(suffix).map(|d| (d, unit)))
    .unwrap_or((t, 1));
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let bytes = digits
        .parse::<u128>()
        .ok()
        .and_then(|n| n.checked_mul(unit))
        .ok_or_else(invalid)?;
    let mib = match rounding {
        Rounding::Up => bytes.div_ceil(MIB),
        Rounding::Down => bytes / MIB,
    };
    if mib > u128::from(MAX_MEMORY_MIB) {
        return Err(format!("memory {text:?}: above {MAX_MEMORY_MIB} MiB"));
    }
    Ok(mib as u32)
}

/// 설정 칸에 친 글자를 읽은 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldRead {
    /// 빈 칸. 값 없음이다(예산은 제한 없음, 세션 사용량은 0).
    Empty,
    /// 읽을 수 없는 글자. 칸은 마지막 값을 그대로 둔다.
    Unreadable,
    /// 꼴은 맞지만 상한을 넘는다. 칸은 상한으로 맞춰 저장한다.
    Above,
    Value(u32),
}

/// 설정 칸의 글자를 [`parse_cpu`]·[`parse_memory`] 로 읽는다. 상한을 넘는 값을 읽을 수 없는 글자와 가른다.
pub fn read_field(
    text: &str,
    parse: fn(&str, Rounding) -> Result<u32, String>,
    rounding: Rounding,
) -> FieldRead {
    if text.trim().is_empty() {
        return FieldRead::Empty;
    }
    match parse(text, rounding) {
        Ok(v) => FieldRead::Value(v),
        Err(e) if e.contains(": above ") => FieldRead::Above,
        Err(_) => FieldRead::Unreadable,
    }
}

/// task `metadata.resources` 또는 예약 요청의 `{cpu?, memory?}` 를 요구량으로 바꾼다(올림).
/// 없는 축은 0 이다. 이름 붙인 한도(`limits`)는 [`parse_limits`] 가 읽는다. 그 밖의 필드는 받지 않는다.
pub fn parse_request(value: &serde_json::Value) -> Result<Amount, String> {
    let obj = value.as_object().ok_or_else(|| {
        "resources must be an object like {\"cpu\": \"2\", \"memory\": \"9Gi\"}".to_string()
    })?;
    if let Some(other) = obj
        .keys()
        .find(|k| *k != "cpu" && *k != "memory" && *k != LIMITS_KEY)
    {
        return Err(format!(
            "resources: unknown field {other:?} (only 'cpu', 'memory' and 'limits' are read)"
        ));
    }
    let text = |key: &str| -> Result<Option<String>, String> {
        match obj.get(key) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
            Some(serde_json::Value::Number(n)) if key == "cpu" => Ok(Some(n.to_string())),
            Some(_) => Err(format!("resources.{key} must be a string")),
        }
    };
    Ok(Amount {
        cpu_millis: text("cpu")?
            .map(|s| parse_cpu(&s, Rounding::Up))
            .transpose()?
            .unwrap_or(0),
        memory_mib: text("memory")?
            .map(|s| parse_memory(&s, Rounding::Up))
            .transpose()?
            .unwrap_or(0),
    })
}

/// 이름 붙인 한도를 적는 필드.
pub const LIMITS_KEY: &str = "limits";
/// 한도 이름의 최대 길이.
pub const MAX_LIMIT_NAME_LEN: usize = 64;

/// 한도 이름으로 쓸 수 있는가. 영문 소문자·숫자·`_`·`-` 이다.
pub fn valid_limit_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_LIMIT_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// `{"<이름>": <양>}` 을 읽는다. 양은 0 보다 큰 정수다. task 의 `resources.limits`(쓰는 양)와 머신의 한도
/// 정의(전체 양)가 같은 모양이다.
pub fn parse_limit_map(value: &serde_json::Value, what: &str) -> Result<Limits, String> {
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{what} must be an object like {{\"build_run\": 1}}"))?;
    let mut limits = Limits::new();
    for (name, amount) in obj {
        if !valid_limit_name(name) {
            return Err(format!(
                "{what}: {name:?} is not a limit name (lowercase letters, digits, '_' and '-', \
                 up to {MAX_LIMIT_NAME_LEN} characters)"
            ));
        }
        let amount = amount
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("{what}.{name} must be a whole number above 0"))?;
        limits.insert(name.clone(), amount);
    }
    Ok(limits)
}

/// task `metadata.resources` 가 적은 이름 붙인 한도의 사용량. 적지 않았으면 비어 있다.
pub fn parse_limits(resources: &serde_json::Value) -> Result<Limits, String> {
    match resources.get(LIMITS_KEY) {
        None | Some(serde_json::Value::Null) => Ok(Limits::new()),
        Some(value) => parse_limit_map(value, "resources.limits"),
    }
}

/// 밀리코어를 사람이 읽는 값으로(정수 코어면 `"2"`, 아니면 `"500m"`).
pub fn format_cpu(millis: u32) -> String {
    if millis.is_multiple_of(1000) {
        (millis / 1000).to_string()
    } else {
        format!("{millis}m")
    }
}

/// MiB 를 사람이 읽는 값으로(나누어떨어지면 `Gi`·`Ti`, 아니면 `Mi`).
pub fn format_memory(mib: u32) -> String {
    if mib != 0 && mib.is_multiple_of(1024 * 1024) {
        format!("{}Ti", mib / (1024 * 1024))
    } else if mib != 0 && mib.is_multiple_of(1024) {
        format!("{}Gi", mib / 1024)
    } else {
        format!("{mib}Mi")
    }
}
