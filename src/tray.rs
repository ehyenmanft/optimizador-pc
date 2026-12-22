use crate::win32::make_ico_rgba;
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
    id_open: MenuId,
    id_turbo: MenuId,
    id_widget: MenuId,
    id_purge: MenuId,
    id_temp: MenuId,
    id_vol: MenuId,
    id_mute: MenuId,
    id_exit: MenuId,
    turbo_item: CheckMenuItem,
    widget_item: CheckMenuItem,
    icon_normal: Icon,
    icon_turbo: Icon,
}

impl AppTray {
    pub fn new(widget_on: bool) -> Result<Self, String> {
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

        Ok(Self {
            tray,
            id_open: open.id().clone(),
            id_turbo: turbo.id().clone(),
            id_widget: widget.id().clone(),
            id_purge: purge.id().clone(),
            id_temp: temp.id().clone(),
            id_vol: vol.id().clone(),
            id_mute: mute.id().clone(),
            id_exit: exit.id().clone(),
            turbo_item: turbo,
            widget_item: widget,
            icon_normal,
            icon_turbo,
        })
    }

    pub fn poll_event(&self) -> Option<TrayAction> {
        let ev = MenuEvent::receiver().try_recv().ok()?;
        let id = &ev.id;
        if id == &self.id_open {
            Some(TrayAction::Open)
        } else if id == &self.id_turbo {
            Some(TrayAction::ToggleTurbo)
        } else if id == &self.id_widget {
            Some(TrayAction::ToggleWidget)
        } else if id == &self.id_purge {
            Some(TrayAction::PurgeRam)
        } else if id == &self.id_temp {
            Some(TrayAction::ClearTemp)
        } else if id == &self.id_vol {
            Some(TrayAction::MaxVolume)
        } else if id == &self.id_mute {
            Some(TrayAction::ToggleMute)
        } else if id == &self.id_exit {
            Some(TrayAction::Exit)
        } else {
            None
        }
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
