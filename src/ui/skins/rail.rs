//! The parts rail: the base, every group (with its elements when open) and the
//! colors, each saying where it comes from. A narrow window gets a dropdown.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{back_button, group_label, SkinsView, Slot};
use crate::osu::skin::element::{ElementId, Group};
use crate::osu::skin::Target;
use crate::ui::{clipped, count, icon, panel, tab_stop};

/// The height of a row of the base, a group or the colors.
const PART_ROW_HEIGHT: f32 = 48.0;
const ELEMENT_ROW_HEIGHT: f32 = 36.0;
/// Puts an element's name under its group's.
const ELEMENT_INDENT: f32 = 38.0;
/// Between the base and the parts: twice the gap between rows, or more.
const BASE_GAP: f32 = 8.0;

/// Every slot in the order of the rail, with the elements of every group.
fn every_slot() -> Vec<Slot> {
    let mut slots = vec![Slot::Base];
    for group in Group::ALL {
        slots.push(Slot::Part(Target::Group(group)));
        slots.extend(group.elements().map(|id| Slot::Part(Target::Element(id))));
    }
    slots.push(Slot::Colors);
    slots
}

impl SkinsView {
    /// Whether the row of the slot has something that is not the base's.
    pub(super) fn differs_from_base(&self, slot: Slot) -> bool {
        match slot {
            Slot::Base => false,
            Slot::Part(target) => self.mix.differs(target),
            Slot::Colors => self.mix.count_changed_colors() > 0,
        }
    }

    /// What a row says under its name: where the part comes from.
    pub(super) fn row_value(&self, slot: Slot) -> String {
        match slot {
            Slot::Base => match self.mix.base() {
                Some(base) => base.name.clone(),
                None => "Choose a skin".to_owned(),
            },
            Slot::Part(target) => self.part_value(target),
            Slot::Colors => self.colors_value(),
        }
    }

    /// What a part that is the base's says.
    pub(super) fn base_value(&self) -> String {
        match self.mix.base() {
            Some(base) => format!("{} (base)", base.name),
            None => "Same as base".to_owned(),
        }
    }

    fn part_value(&self, target: Target) -> String {
        let own = self.mix.other_than_base(target).map(|skin| &*skin.name);
        let apart = match target {
            Target::Group(group) => self.mix.elements_from_elsewhere(group),
            Target::Element(_) => 0,
        };
        if apart == 0 {
            return own.map_or_else(|| self.base_value(), str::to_owned);
        }
        let apart = count(apart, "element changed", "elements changed");
        match own {
            Some(name) => format!("{name}, {apart}"),
            None => apart,
        }
    }

    pub(super) fn render_rail(&self, cx: &mut Context<Self>) -> Div {
        let mut rows = Vec::new();
        for slot in every_slot() {
            match slot {
                Slot::Part(Target::Element(id)) => {
                    if self.open_groups.contains(&id.element().group) {
                        rows.push(self.render_element_row(id, cx).into_any_element());
                    }
                }
                _ => rows.push(self.render_part_row(slot, cx).into_any_element()),
            }
            if slot == Slot::Base {
                rows.push(div().flex_shrink_0().h(px(BASE_GAP)).into_any_element());
            }
        }
        panel(cx).size_full().child(
            v_flex()
                .id("parts")
                .role(Role::Navigation)
                .aria_label("Parts")
                .flex_1()
                .min_h_0()
                .p_2()
                .gap(px(2.))
                .overflow_y_scroll()
                .children(rows),
        )
    }

    /// What a row of a part and one of an element share.
    fn style_rail_row(
        &self,
        row: Stateful<Div>,
        slot: Slot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = slot.label();
        let active = self.slot == slot;
        let value = self.row_value(slot);
        let theme = cx.theme();
        tab_stop(row, cx)
            .role(Role::Button)
            .aria_label(format!("{label}: {value}"))
            .aria_selected(active)
            .flex()
            .flex_shrink_0()
            .items_center()
            .pl(px(10.))
            .pr(px(6.))
            .gap_3()
            .rounded(theme.radius)
            .cursor_pointer()
            .when(active, |el| el.bg(theme.list_active))
            .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, _, window, cx| this.select(slot, window, cx)))
    }

    fn render_back_to_base_button(&self, slot: Slot, cx: &mut Context<Self>) -> Option<Button> {
        match slot {
            Slot::Base => None,
            Slot::Part(target) => self.mix.differs(target).then(|| {
                back_button("back-to-base").on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.back_to_base(target, cx);
                }))
            }),
            Slot::Colors => self.render_all_colors_back(cx),
        }
    }

    fn render_chevron(&self, group: Group, cx: &mut Context<Self>) -> Button {
        let open = self.open_groups.contains(&group);
        let label = group_label(group);
        let (icon_name, action) = if open {
            ("chevron-down", "Hide elements")
        } else {
            ("chevron-right", "Show elements")
        };
        Button::new("open")
            .debug_selector(move || format!("open-{label}"))
            .ghost()
            .small()
            // Right and Left on the row do the same, without 13 more stops.
            .tab_stop(false)
            .icon(icon(icon_name))
            .accessibility_label(format!("{action} of {label}"))
            .tooltip(action)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_group_open(group, !open, cx);
            }))
    }

    fn render_part_row(&self, slot: Slot, cx: &mut Context<Self>) -> impl IntoElement {
        let label = slot.label();
        let value = self.row_value(slot);
        let value_color = value_color(self.differs_from_base(slot), cx);
        let icon_color = if self.slot == slot {
            cx.theme().primary
        } else {
            cx.theme().muted_foreground
        };
        let mut row = div()
            .id(label)
            .debug_selector(move || format!("slot-{label}"));
        let mut chevron = None;
        if let Slot::Part(Target::Group(group)) = slot {
            row = row
                .track_focus(&self.group_focus[group as usize])
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    match event.keystroke.key.as_str() {
                        "right" => this.set_group_open(group, true, cx),
                        "left" => this.set_group_open(group, false, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }));
            chevron = Some(self.render_chevron(group, cx));
        }
        let back_to_base = self.render_back_to_base_button(slot, cx);
        self.style_rail_row(row, slot, cx)
            .h(px(PART_ROW_HEIGHT))
            .child(
                icon(slot.icon())
                    .size_4()
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(clipped((label, 0usize), label))
                    .child(
                        clipped((label, 1usize), value)
                            .text_xs()
                            .text_color(value_color),
                    ),
            )
            .children(back_to_base)
            .children(chevron)
    }

    fn render_element_row(&self, id: ElementId, cx: &mut Context<Self>) -> impl IntoElement {
        let slot = Slot::Part(Target::Element(id));
        let label = id.element().label;
        let group = group_label(id.element().group);
        let value = self.row_value(slot);
        let value_color = value_color(self.differs_from_base(slot), cx);
        let back_to_base = self.render_back_to_base_button(slot, cx);
        let row = div()
            .id(("element", id.index()))
            .debug_selector(move || format!("element-{group}-{label}"));
        self.style_rail_row(row, slot, cx)
            .h(px(ELEMENT_ROW_HEIGHT))
            .pl(px(ELEMENT_INDENT))
            .child(
                clipped(("element-label", id.index()), label)
                    .flex_1()
                    // The name of a skin gives way before that of the element.
                    .min_w(px(88.)),
            )
            .child(
                clipped(("element-value", id.index()), value)
                    .min_w_0()
                    .max_w(relative(0.45))
                    .text_xs()
                    .text_color(value_color),
            )
            .children(back_to_base)
    }

    /// The rail of a narrow window: one dropdown of every part.
    pub(super) fn render_part_select(&self, cx: &mut Context<Self>) -> Div {
        let slot = self.slot;
        let shown = format!("{} · {}", slot.label(), self.row_value(slot));
        let view = cx.entity();
        let menu = move |menu: gpui_kit::component::menu::PopupMenu,
                         _: &mut Window,
                         cx: &mut Context<_>| {
            let this = view.read(cx);
            let mut menu = menu.scrollable(true).max_h(px(360.));
            for slot in every_slot() {
                let indent = if slot.is_element() { "      " } else { "" };
                let label = format!("{indent}{} · {}", slot.label(), this.row_value(slot));
                let view = view.clone();
                let item = PopupMenuItem::new(label)
                    .checked(this.slot == slot)
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| this.select(slot, window, cx))
                    });
                menu = menu.item(item);
            }
            menu
        };
        h_flex()
            .flex_shrink_0()
            .gap_2()
            .child(
                div().flex_1().min_w_0().child(
                    Button::new("part-select")
                        .debug_selector(|| "part-select".into())
                        .outline()
                        .w_full()
                        .accessibility_label(format!("Part: {shown}"))
                        .child(clipped("part-select-label", shown).flex_1())
                        .dropdown_caret(true)
                        .dropdown_menu(menu),
                ),
            )
            .children(
                self.render_back_to_base_button(slot, cx)
                    .map(|button| button.outline()),
            )
    }
}

/// Stands out what is not the base's.
fn value_color(differs: bool, cx: &App) -> Hsla {
    if differs {
        cx.theme().primary
    } else {
        cx.theme().muted_foreground
    }
}
