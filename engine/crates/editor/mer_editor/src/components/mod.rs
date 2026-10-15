//! Studio controls ported from shadcn/ui Mira.
//! The shell composes these. It does not draw its own buttons, fields, or menus.

mod aspect_ratio;
mod badge;
mod breadcrumb;
mod button;
mod card;
mod command;
mod dropdown_menu;
mod empty;
mod field;
mod icons;
mod input;
mod item;
mod kbd;
mod label;
mod popover;
mod resizable;
mod scroll_area;
mod separator;
mod sidebar;
mod slider;
mod switch;
pub(crate) mod theme;
mod toggle;
mod toggle_group;
mod tooltip;

pub(crate) use aspect_ratio::show as aspect_ratio;
pub(crate) use badge::{badge, Variant as BadgeVariant};
pub(crate) use breadcrumb::show as breadcrumb;
pub(crate) use button::{
    paint_close, tile as button_tile, Button, Size as ButtonSize, Variant as ButtonVariant,
};
pub(crate) use card::{card, sections as card_sections};
pub(crate) use command::{overlay as command_overlay, Event as CommandEvent, Row as CommandRow};
pub(crate) use dropdown_menu::{item as menu_item, menu as dropdown, separator as menu_separator};
pub(crate) use empty::{empty, empty_icon, paint as empty_paint};
pub(crate) use field::{group as field_group, label as field_label, muted_value, row as field_row};
pub(crate) use icons::{
    app_window, book_open, boxes, chevron_down, chevron_left, chevron_right, circle,
    file as file_icon, file_text, folder as folder_icon, gear, globe, inbox, message, panel, plus,
    search as search_icon,
};
pub(crate) use input::{
    area as textarea, composer, plain as plain_text, sidebar as sidebar_input,
    singleline as text_input, singleline_width as text_input_width, ComposerEvent,
};
pub(crate) use item::{item, selectable as item_selectable};
pub(crate) use kbd::kbd;
pub(crate) use label::label;
pub(crate) use popover::at as popover_at;
pub(crate) use resizable::edge as resize_edge;
pub(crate) use scroll_area::{horizontal as scroll_x, vertical as scroll_y};
pub(crate) use separator::{horizontal as separator, spaced as separator_spaced};
pub(crate) use sidebar::{
    content as sidebar_content, context as sidebar_context, footer as sidebar_footer,
    group as sidebar_group, group_label, header as sidebar_header, menu as sidebar_menu,
    menu_action, menu_button, menu_sub, menu_sub_button, menu_sub_muted, rail as sidebar_rail,
    regions as sidebar_regions, separator as sidebar_separator, Ctx as SidebarCtx,
};
pub(crate) use slider::{slider, slider_sized};
pub(crate) use switch::switch;
pub(crate) use theme::apply;
pub(crate) use toggle::toggle;
pub(crate) use toggle_group::single as toggle_group;
pub(crate) use tooltip::tip;
