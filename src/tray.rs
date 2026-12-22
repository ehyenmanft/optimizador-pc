use crate::win32::make_ico_rgba;
use eframe::egui::Context;
use std::sync::mpsc::{self, Receiver};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub enum TrayAction {
    Open,
    ToggleTurbo,
    ToggleWidget,
    PurgeRam,
    ClearTemp,
    MaxVolume,
    ToggleMute,
    Exit,
}

pub struct AppTray {
    tray: TrayIcon,
    rx: Receiver<TrayAction>,
    turbo_item: CheckMenuItem,
    widget_item: CheckMenuItem,
    icon_normal: Icon,
    icon_turbo: Icon,
}

impl AppTray {
    pub fn new(widget_on: bool, ctx: Context) -> Result<Self, String> {
        let menu = Menu::new();
        let open = MenuItem::new("Abrir Optimizador PC", true, None);
        let turbo = CheckMenuItem::new("Modo Turbo", true, false, None);
        let widget = CheckMenuItem::new("Widget flotante", true, widget_on, None);
        let purge = MenuItem::new("Liberar memoria", true, None);
        let temp = MenuItem::new("Limpiar temporales", true, None);
        let vol = MenuItem::new("Volumen al 100%", true, None);
        let mute = MenuItem::new("Silenciar / activar sonido", true, None);
        let exit = MenuItem::new("Salir", true, None);

        let _ = menu.append(&open);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&turbo);
        let _ = menu.append(&widget);
        let _ = menu.append(&purge);
        let _ = menu.append(&temp);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&vol);
        let _ = menu.append(&mute);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&exit);

        let (rn, wn, hn) = make_ico_rgba(false);
        let icon_normal = Icon::from_rgba(rn, wn, hn).map_err(|e| e.to_string())?;
        let (rt, wt, ht) = make_ico_rgba(true);
        let icon_turbo = Icon::from_rgba(rt, wt, ht).map_err(|e| e.to_string())?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Optimizador PC")
            .with_icon(icon_normal.clone())
            .build()
            .map_err(|e| e.to_string())?;

        let id_open: MenuId = open.id().clone();
        let id_turbo: MenuId = turbo.id().clone();
        let id_widget: MenuId = widget.id().clone();
        let id_purge: MenuId = purge.id().clone();
        let id_temp: MenuId = temp.id().clone();
        let id_vol: MenuId = vol.id().clone();
        let id_mute: MenuId = mute.id().clone();
        let id_exit: MenuId = exit.id().clone();

        let (tx, rx) = mpsc::channel();
        // Immediate Win32-thread event handler: wakes egui even when hidden to tray,
        // and guarantees "Salir" ALWAYS terminates the process cleanly within 200ms.
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            let id = &ev.id;
            let action = if id == &id_open {
                Some(TrayAction::Open)
            } else if id == &id_turbo {
                Some(TrayAction::ToggleTurbo)
            } else if id == &id_widget {
                Some(TrayAction::ToggleWidget)
            } else if id == &id_purge {
                Some(TrayAction::PurgeRam)
            } else if id == &id_temp {
                Some(TrayAction::ClearTemp)
            } else if id == &id_vol {
                Some(TrayAction::MaxVolume)
            } else if id == &id_mute {
                Some(TrayAction::ToggleMute)
            } else if id == &id_exit {
                Some(TrayAction::Exit)
            } else {
                None
            };
            if let Some(act) = action {
                let is_exit = matches!(act, TrayAction::Exit);
                let _ = tx.send(act);
                ctx.request_repaint();
                if is_exit {
                    // Hide both windows immediately and terminate cleanly even if hidden to tray.
                    crate::win32::hide_window_by_title("Widget Optimizador PC");
                    crate::win32::hide_window_by_title("Optimizador PC");
                    std::thread::spawn(|| {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        std::process::exit(0);
                    });
                }
            }
        }));

        Ok(Self {
            tray,
            rx,
            turbo_item: turbo,
            widget_item: widget,
            icon_normal,
            icon_turbo,
        })
    }

    pub fn poll_event(&self) -> Option<TrayAction> {
        self.rx.try_recv().ok()
    }

    pub fn set_turbo(&self, on: bool) {
        self.turbo_item.set_checked(on);
        let _ = self.tray.set_icon(Some(if on {
            self.icon_turbo.clone()
        } else {
            self.icon_normal.clone()
        }));
    }

    pub fn set_widget(&self, on: bool) {
        self.widget_item.set_checked(on);
    }

    pub fn set_tooltip(&self, tip: &str) {
        let _ = self.tray.set_tooltip(Some(tip));
    }
}
