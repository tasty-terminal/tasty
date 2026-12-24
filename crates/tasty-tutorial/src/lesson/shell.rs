//! 셸마다 다른 따옴표 규칙에 맞춘 명령. 카드에 보이는 글과 복사 값이 모두 여기서 나온다.
use crate::PRACTICE_RUN_NAME;

/// 연습 터미널에서 도는 셸의 따옴표 규칙.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommandShell {
    /// POSIX 셸과 PowerShell 7.3 이상. Git Bash와 WSL도 여기에 든다. 셸을 모를 때도 이것을 쓴다.
    #[default]
    Standard,
    /// `powershell.exe`(5.1). 큰따옴표를 역슬래시로 감싸지 않으면 실행 파일에 넘길 때 사라진다.
    WindowsPowerShell,
    /// `cmd.exe`. 작은따옴표를 따옴표로 보지 않는다.
    Cmd,
}

impl CommandShell {
    /// 셸 프로세스의 이름으로 고른다. 대소문자와 `.exe`는 보지 않는다.
    pub fn of_process(name: &str) -> Self {
        match tasty_utils::program_stem(name)
            .to_ascii_lowercase()
            .as_str()
        {
            "powershell" => Self::WindowsPowerShell,
            "cmd" => Self::Cmd,
            _ => Self::Standard,
        }
    }

    /// 이 컴퓨터의 이름을 답하는 task를 네트워크에 맡기는 명령.
    pub(super) fn hand_command(self) -> String {
        let definition = r#"{"kind":"run","command":["hostname"]}"#;
        let escaped = || definition.replace('"', r#"\""#);
        let argument = match self {
            Self::Standard => format!("'{definition}'"),
            Self::WindowsPowerShell => format!("'{}'", escaped()),
            Self::Cmd => format!("\"{}\"", escaped()),
        };
        format!("tasty agent task-create --name {PRACTICE_RUN_NAME} --command {argument}")
    }
}

#[cfg(test)]
mod tests {
    use super::CommandShell::{self, Cmd, Standard, WindowsPowerShell};

    /// 셋 모두 실제 Windows에서 해당 셸이 원래 JSON을 인자 하나로 넘기는 것을 확인한 글이다.
    #[test]
    fn each_shell_gets_the_quoting_it_passes_on_unchanged() {
        for (shell, argument) in [
            (Standard, r#"'{"kind":"run","command":["hostname"]}'"#),
            (
                WindowsPowerShell,
                r#"'{\"kind\":\"run\",\"command\":[\"hostname\"]}'"#,
            ),
            (Cmd, r#""{\"kind\":\"run\",\"command\":[\"hostname\"]}""#),
        ] {
            assert_eq!(
                shell.hand_command(),
                format!("tasty agent task-create --name tutorial-where --command {argument}")
            );
        }
    }

    #[test]
    fn the_shell_is_known_by_its_process_name() {
        for (name, shell) in [
            ("powershell.exe", WindowsPowerShell),
            ("PowerShell.EXE", WindowsPowerShell),
            ("cmd.exe", Cmd),
            ("pwsh.exe", Standard),
            ("bash.exe", Standard),
            ("wsl.exe", Standard),
            ("zsh", Standard),
        ] {
            assert_eq!(CommandShell::of_process(name), shell, "{name}");
        }
    }
}
