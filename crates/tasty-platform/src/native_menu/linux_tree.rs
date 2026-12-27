//! 최상위 메뉴와 하위 메뉴를 한 묶음으로 만들고 닫는다.
//! GTK는 메뉴마다 별도 창을 띄우고, 최상위 메뉴의 popdown은 펼쳐진 하위 메뉴 창을 닫지 않는다.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib::WeakRef;
use gtk::prelude::*;

use super::super::MenuItem;
use super::outside_press::OutsidePress;

/// 부모가 자식보다 앞에 오는 순서로 담은 메뉴 목록. 메뉴는 GTK가 소유하므로 약한 참조만 갖는다.
#[derive(Clone, Default)]
pub(super) struct MenuTree(Rc<RefCell<Vec<WeakRef<gtk::Menu>>>>);

impl MenuTree {
    /// `items`로 최상위 메뉴와 모든 하위 메뉴를 만든다. 고른 말단 행의 id는 `selected`에 남는다.
    pub(super) fn build(items: &[MenuItem], selected: &Rc<Cell<Option<u32>>>) -> (gtk::Menu, Self) {
        let tree = Self::default();
        let root = tree.add_menu(items, selected);
        root.show_all();
        (root, tree)
    }

    fn add_menu(&self, items: &[MenuItem], selected: &Rc<Cell<Option<u32>>>) -> gtk::Menu {
        let menu = gtk::Menu::new();
        self.0.borrow_mut().push(menu.downgrade());
        for item in items {
            if item.is_separator() {
                menu.append(&gtk::SeparatorMenuItem::new());
                continue;
            }
            let row = super::menu_item(item);
            row.set_sensitive(item.is_active());
            if let Some(tooltip) = &item.tooltip {
                row.set_tooltip_text(Some(tooltip));
            }
            if let Some(children) = &item.submenu {
                // 비활성 부모는 GTK가 펼치지 않는다. 자식이 없으면 빈 메뉴를 붙이지 않는다.
                if !children.is_empty() {
                    let submenu = self.add_menu(children, selected);
                    submenu.show_all();
                    row.set_submenu(Some(&submenu));
                }
            } else if item.enabled {
                let id = item.id;
                let selected = Rc::clone(selected);
                row.connect_activate(move |_| {
                    selected.set(Some(id));
                });
            }
            menu.append(&row);
        }
        menu
    }

    pub(super) fn menus(&self) -> Vec<gtk::Menu> {
        self.0
            .borrow()
            .iter()
            .filter_map(WeakRef::upgrade)
            .collect()
    }

    /// 펼쳐진 하위 메뉴부터 최상위 메뉴까지 닫고, 각 메뉴가 잡은 GTK grab을 푼다.
    pub(super) fn close(&self) {
        for menu in self.menus().iter().rev() {
            menu.deactivate();
            menu.popdown();
        }
    }

    /// 화면 좌표가 열려 있는 메뉴 중 하나의 안인지. 하위 메뉴는 별도 창이라 한 메뉴의 크기로는 판정할 수 없다.
    fn contains_root(&self, x: f64, y: f64) -> bool {
        self.menus().iter().any(|menu| {
            let Some(window) = menu.window().filter(|_| menu.is_mapped()) else {
                return false;
            };
            let (_, left, top) = window.origin();
            let (dx, dy) = (x - f64::from(left), y - f64::from(top));
            dx >= 0.0
                && dy >= 0.0
                && dx < f64::from(menu.allocated_width())
                && dy < f64::from(menu.allocated_height())
        })
    }

    /// 열린 모든 메뉴의 밖을 누르면 전부 닫고 `done`을 세운다. GTK는 펼쳐진 메뉴 중 가장 안쪽 메뉴에
    /// 바깥 클릭을 전달하므로 모든 메뉴에 건다. 우클릭이면 누른 자리를 `press`에 남긴다.
    pub(super) fn close_on_outside_press(&self, done: &Rc<Cell<bool>>, press: &OutsidePress) {
        for menu in self.menus() {
            let tree = self.clone();
            let done = Rc::clone(done);
            let press = press.clone();
            menu.connect_button_press_event(move |menu, event| {
                let (x, y) = event.root();
                if !tree.contains_root(x, y) {
                    press.note(event, menu.scale_factor());
                    tree.close();
                    done.set(true);
                }
                gtk::glib::Propagation::Proceed
            });
        }
    }
}
