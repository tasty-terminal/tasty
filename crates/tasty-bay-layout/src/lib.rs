#![forbid(unsafe_code)]

//! 창의 네 변 자리(Bay)와 가운데 영역의 사각형을 계산한다. 그리지 않고 좌표만 낸다.
//! egui·Theme·설정·본체 타입에 의존하지 않으므로 어느 창이든 같은 계산을 쓴다.
//!
//! # 좌표계
//!
//! 입력 `bounds`와 출력 사각형은 모두 [`PhysicalRect`]다. Bay의 두께만 [`LogicalPx`]로 받고
//! 계산할 때 배율을 곱한다. 물리 픽셀 경계에 맞추지 않는다.
//!
//! # 호출자가 맡는 것
//!
//! 타이틀바나 상태바처럼 Bay가 아닌 띠는 이 크레이트가 모른다. 호출자가 그 띠를 뺀 사각형을
//! `bounds`로 넘기거나, 받은 가운데 사각형에서 뺀다.

mod stack;
#[cfg(test)]
mod tests;

pub use stack::{SolvedStack, StackLength, StackSpan, solve_stack};

use tasty_type_geometry::length::{LogicalPx, PhysicalPx};
use tasty_type_geometry::rect::PhysicalRect;

/// Bay가 붙는 변.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BaySide {
    Left,
    Right,
    Top,
    Bottom,
}

/// 두 Bay가 만나는 모서리.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BayCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// 모서리를 차지하는 쪽. 그쪽 Bay가 없거나 숨겨졌으면 맞닿은 다른 Bay가 차지한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CornerOwner {
    /// 좌·우 Bay가 차지한다. 그 Bay가 창의 위아래 끝까지 이어진다.
    #[default]
    LeftRight,
    /// 상·하 Bay가 차지한다. 그 Bay가 창의 좌우 끝까지 이어진다.
    TopBottom,
}

/// 네 모서리의 소유.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BayCorners {
    pub top_left: CornerOwner,
    pub top_right: CornerOwner,
    pub bottom_left: CornerOwner,
    pub bottom_right: CornerOwner,
}

impl BayCorners {
    /// 네 모서리를 모두 같은 쪽에 준다.
    pub const fn all(owner: CornerOwner) -> Self {
        Self {
            top_left: owner,
            top_right: owner,
            bottom_left: owner,
            bottom_right: owner,
        }
    }

    pub const fn owner(&self, corner: BayCorner) -> CornerOwner {
        match corner {
            BayCorner::TopLeft => self.top_left,
            BayCorner::TopRight => self.top_right,
            BayCorner::BottomLeft => self.bottom_left,
            BayCorner::BottomRight => self.bottom_right,
        }
    }
}

/// 한 변의 자리. 좌·우 Bay의 두께는 폭이고 상·하 Bay의 두께는 높이다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bay {
    pub thickness: LogicalPx,
    /// 숨긴 Bay는 자리를 차지하지 않고 모서리도 내준다.
    pub hidden: bool,
}

impl Bay {
    pub const fn shown(thickness: LogicalPx) -> Self {
        Self {
            thickness,
            hidden: false,
        }
    }
}

/// 창 하나의 배치. 없는 변은 `None`이다.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BayLayout {
    pub left: Option<Bay>,
    pub right: Option<Bay>,
    pub top: Option<Bay>,
    pub bottom: Option<Bay>,
    pub corners: BayCorners,
}

impl BayLayout {
    pub const fn bay(&self, side: BaySide) -> Option<Bay> {
        match side {
            BaySide::Left => self.left,
            BaySide::Right => self.right,
            BaySide::Top => self.top,
            BaySide::Bottom => self.bottom,
        }
    }

    /// 그 변의 Bay가 자리를 차지하는지.
    pub fn is_shown(&self, side: BaySide) -> bool {
        self.bay(side).is_some_and(|bay| !bay.hidden)
    }

    /// 자리를 차지하는 Bay의 두께. 없거나 숨겼으면 0이다.
    pub fn shown_thickness(&self, side: BaySide) -> LogicalPx {
        match self.bay(side) {
            Some(bay) if !bay.hidden => bay.thickness,
            _ => LogicalPx(0.0),
        }
    }
}

/// [`solve`]의 결과. 자리를 차지하지 않는 변은 `None`이다.
#[derive(Debug, Clone, Copy)]
pub struct SolvedLayout {
    pub left: Option<PhysicalRect>,
    pub right: Option<PhysicalRect>,
    pub top: Option<PhysicalRect>,
    pub bottom: Option<PhysicalRect>,
    /// Bay가 차지하고 남은 가운데 영역.
    pub center: PhysicalRect,
}

impl SolvedLayout {
    pub const fn bay(&self, side: BaySide) -> Option<PhysicalRect> {
        match side {
            BaySide::Left => self.left,
            BaySide::Right => self.right,
            BaySide::Top => self.top,
            BaySide::Bottom => self.bottom,
        }
    }
}

/// 배치와 창 사각형에서 Bay별 사각형과 가운데 사각형을 계산한다.
///
/// 가운데 사각형의 폭과 높이는 1px 아래로 내려가지 않는다. 최소 창 크기를 지키지 않는 환경에서
/// 뒤따르는 격자 계산이 0으로 나누지 않게 하는 보호 계산이다.
pub fn solve(layout: &BayLayout, bounds: PhysicalRect, scale_factor: f32) -> SolvedLayout {
    let zero = PhysicalPx(0.0);
    let one = PhysicalPx(1.0);
    let physical = |side| layout.shown_thickness(side).to_physical(scale_factor);

    // 가운데에 1px을 남기고 좌·상 Bay부터 채운다. 우·하 Bay는 남은 길이 안에서만 자리를 얻는다.
    // Bay가 얻는 길이는 0 아래로 내려가지 않는다. bounds가 1px보다 작아도 가운데의 원점은 밀리지 않는다.
    let left = physical(BaySide::Left).min(bounds.width - one).max(zero);
    let right = physical(BaySide::Right).min((bounds.width - one - left).max(zero));
    let top = physical(BaySide::Top).min(bounds.height - one).max(zero);
    let bottom = physical(BaySide::Bottom).min((bounds.height - one - top).max(zero));

    // 모서리를 맞닿은 Bay에 내준 만큼 줄어드는 길이. 내줄 Bay가 자리를 차지할 때만 줄어든다.
    let yields = |corner, owner: CornerOwner, other: BaySide, amount: PhysicalPx| {
        if layout.corners.owner(corner) == owner && layout.is_shown(other) {
            amount
        } else {
            zero
        }
    };

    let column = |x: PhysicalPx, width: PhysicalPx, top_corner, bottom_corner| {
        let head = yields(top_corner, CornerOwner::TopBottom, BaySide::Top, top);
        let tail = yields(
            bottom_corner,
            CornerOwner::TopBottom,
            BaySide::Bottom,
            bottom,
        );
        PhysicalRect {
            x,
            y: bounds.y + head,
            width,
            height: (bounds.height - head - tail).max(zero),
        }
    };
    let row = |y: PhysicalPx, height: PhysicalPx, left_corner, right_corner| {
        let head = yields(left_corner, CornerOwner::LeftRight, BaySide::Left, left);
        let tail = yields(right_corner, CornerOwner::LeftRight, BaySide::Right, right);
        PhysicalRect {
            x: bounds.x + head,
            y,
            width: (bounds.width - head - tail).max(zero),
            height,
        }
    };

    SolvedLayout {
        left: layout
            .is_shown(BaySide::Left)
            .then(|| column(bounds.x, left, BayCorner::TopLeft, BayCorner::BottomLeft)),
        right: layout.is_shown(BaySide::Right).then(|| {
            column(
                bounds.x + bounds.width - right,
                right,
                BayCorner::TopRight,
                BayCorner::BottomRight,
            )
        }),
        top: layout
            .is_shown(BaySide::Top)
            .then(|| row(bounds.y, top, BayCorner::TopLeft, BayCorner::TopRight)),
        bottom: layout.is_shown(BaySide::Bottom).then(|| {
            row(
                bounds.y + bounds.height - bottom,
                bottom,
                BayCorner::BottomLeft,
                BayCorner::BottomRight,
            )
        }),
        center: PhysicalRect {
            x: bounds.x + left,
            y: bounds.y + top,
            width: (bounds.width - left - right).max(one),
            height: (bounds.height - top - bottom).max(one),
        },
    }
}
