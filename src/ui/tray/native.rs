//! Native menus and icons stay on the eframe event-loop thread.

use std::sync::{Arc, mpsc::Sender};

use anyhow::Result;
use eframe::egui;
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
};

use super::{Entry, ICON_SIZE, TrayCommand, TrayState, render_tray_icon};

pub(super) struct NativeTray {
    icon: TrayIcon,
    ctx: egui::Context,
    tx: Sender<TrayCommand>,
}

fn icon(state: &TrayState) -> Result<Icon> {
    Ok(Icon::from_rgba(
        render_tray_icon(state.accent()),
        ICON_SIZE,
        ICON_SIZE,
    )?)
}

fn menu(state: &TrayState) -> Result<(Menu, Vec<(MenuId, TrayCommand)>)> {
    let menu = Menu::new();
    let mut actions = Vec::with_capacity(6);
    for entry in state.menu() {
        match entry {
            Entry::Header(text) => {
                menu.append(&MenuItem::new(text.replace('&', "&&"), false, None))?
            }
            Entry::Separator => menu.append(&PredefinedMenuItem::separator())?,
            Entry::Action(label, command) => {
                let item = MenuItem::new(label, true, None);
                actions.push((item.id().clone(), command));
                menu.append(&item)?;
            }
        }
    }
    Ok((menu, actions))
}

impl NativeTray {
    pub(super) fn new(
        ctx: egui::Context,
        state: &TrayState,
        tx: Sender<TrayCommand>,
    ) -> Result<Self> {
        let (menu, actions) = menu(state)?;
        let icon = TrayIconBuilder::new()
            .with_icon(icon(state)?)
            .with_tooltip(format!("p2p-vpn · {}", state.description()))
            .with_menu(Box::new(menu))
            .build()?;
        let tray = Self { icon, ctx, tx };
        tray.bind(actions);
        Ok(tray)
    }

    pub(super) fn update(&self, state: &TrayState) -> Result<()> {
        let (menu, actions) = menu(state)?;
        self.icon.set_menu(Some(Box::new(menu)));
        self.bind(actions);
        self.icon.set_icon(Some(icon(state)?))?;
        self.icon
            .set_tooltip(Some(format!("p2p-vpn · {}", state.description())))?;
        Ok(())
    }

    fn bind(&self, actions: Vec<(MenuId, TrayCommand)>) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            if let Some((_, cmd)) = actions.iter().find(|(id, _)| id == event.id()) {
                let _ = tx.send(cmd.clone());
                ctx.request_repaint();
            }
        })));
    }
}

impl Drop for NativeTray {
    fn drop(&mut self) {
        MenuEvent::set_event_handler(None);
    }
}
