//! 튜토리얼의 지금 상태로 카드를 만든다.
use super::{
    Card, CommandState, CommandStep, Handout, LessonCard, PrepareState, ProfileState, Translate,
};
use crate::network::Judgement;
use crate::{Reading, TutorialRuntime};

impl TutorialRuntime {
    /// 지금 단계의 카드. 좁은 말풍선을 쓰는 단계면 `None`이다.
    pub fn lesson_card(&self, tr: Translate<'_>) -> Option<LessonCard> {
        let active = self.active?;
        let entry = self.entry(active.topic);
        let position = self.position()?;
        let step = (position.number, position.total);
        let card = match entry.steps[active.step].card {
            Card::Callout => return None,
            Card::Situation => LessonCard::situation(tr, entry.branches, self.selected_branch()),
            Card::Find => LessonCard::find(tr, step, &self.network().master_state()),
            Card::Profile => LessonCard::profile(
                tr,
                step,
                &ProfileState {
                    profiles: &self.network().profiles,
                    selected: self.selected_profile(),
                    check: self.check_state(),
                },
            ),
            Card::Prepare => {
                LessonCard::prepare(tr, step, self.remote_master(), &self.prepare_state())
            }
            Card::Command(command) => LessonCard::command(
                tr,
                step,
                command,
                self.practice_shell,
                &self.command_state(command),
                self.handout(command),
            ),
            Card::Picture(scene) => LessonCard::picture(tr, step, scene),
        };
        Some(if self.save_error {
            card.save_failed(tr)
        } else {
            card
        })
    }

    /// 명령을 내줄 수 있는지. 러너를 켜면 함께 시작될 task 수와, 새 실행과 가릴 전부터 있던 실행은 명령을 내주기 전에
    /// 알아야 한다.
    fn handout(&self, command: CommandStep) -> Handout {
        match (command, &self.network().runner) {
            (CommandStep::Runner, Reading::Ready(runner)) => Handout::Offered {
                waiting_tasks: runner.waiting,
            },
            (CommandStep::Runner, Reading::Loading | Reading::Unavailable(_)) => Handout::Withheld,
            (CommandStep::Hand, _) if !self.knows_earlier_runs() => Handout::Withheld,
            _ => Handout::Offered { waiting_tasks: 0 },
        }
    }

    fn prepare_state(&self) -> PrepareState {
        if self.connecting {
            PrepareState::Connecting
        } else if self.preparing {
            PrepareState::Creating
        } else if let Some(error) = &self.setup_error {
            PrepareState::Failed(error.clone())
        } else if self.ready() {
            PrepareState::Open
        } else {
            PrepareState::Idle
        }
    }

    fn command_state(&self, command: CommandStep) -> CommandState {
        match self.judgement() {
            None | Some(Judgement::Loading) => CommandState::Reading,
            Some(Judgement::Waiting) => CommandState::Waiting,
            Some(Judgement::RunFailed) => CommandState::RunFailed,
            Some(Judgement::Unavailable(reason)) => CommandState::Unreadable(reason),
            Some(Judgement::Met) if command == CommandStep::Where => {
                match self.practice_run().map(|run| &run.placed_on) {
                    Some(Reading::Ready(Some(machine))) => CommandState::RanOn(machine.clone()),
                    Some(Reading::Ready(None)) => CommandState::RanOnMaster,
                    // 맡은 컴퓨터를 모르면 이 판정이 나오지 않는다.
                    Some(Reading::Loading | Reading::Unavailable(_)) | None => {
                        CommandState::Reading
                    }
                }
            }
            Some(Judgement::Met) => CommandState::Done,
        }
    }
}
