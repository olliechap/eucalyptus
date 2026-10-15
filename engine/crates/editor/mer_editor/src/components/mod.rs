//! Studio controls ported from shadcn/ui Mira.
//! The shell composes these. It does not draw its own buttons, fields, or menus.

mod badge;
mod button;
mod card;
mod command;
mod dropdown_menu;
mod empty;
mod icons;
mod input;
mod item;
mod kbd;
mod label;
mod scroll_area;
mod separator;
mod sidebar;
mod slider;
mod switch;
pub(crate) mod theme;
mod toggle;
mod tooltip;

pub(crate) use badge::{badge, Variant as BadgeVariant};
pub(crate) use button::{paint_close, Button, Size as ButtonSize, Variant as ButtonVariant};
pub(crate) use card::card;
pub(crate) use command::{overlay as command_overlay, Event as CommandEvent, Row as CommandRow};
pub(crate) use dropdown_menu::{item as menu_item, menu as dropdown, separator as menu_separator};
pub(crate) use empty::empty;
pub(crate) use icons::{
    chevron_down, chevron_left, chevron_right, file as file_icon, folder as folder_icon, gear,
    panel, plus, search as search_icon,
};
pub(crate) use input::{area as textarea, sidebar as sidebar_input, singleline as text_input};
pub(crate) use item::item;
pub(crate) use kbd::kbd;
pub(crate) use label::label;
pub(crate) use scroll_area::{horizontal as scroll_x, vertical as scroll_y};
pub(crate) use separator::{horizontal as separator, spaced as separator_spaced};
pub(crate) use sidebar::{
    content as sidebar_content, context as sidebar_context, footer as sidebar_footer,
    group as sidebar_group, group_label, header as sidebar_header, menu as sidebar_menu,
    menu_action, menu_button, menu_sub, menu_sub_button, rail as sidebar_rail,
    regions as sidebar_regions, separator as sidebar_separator, Ctx as SidebarCtx,
};
pub(crate) use slider::slider;
pub(crate) use switch::switch;
pub(crate) use theme::apply;
pub(crate) use toggle::toggle;
pub(crate) use tooltip::tip;
