// Copyright (C) 2026 Dennis Durling
// This file is part of RNAAPI Rust API Client Library, licensed
// under the GNU General Public License v3.0
//! Desktop window for the NetActuate API, built on the `rnaapi` crate.
//!
//! The sections match `rnatui`. The window opens on Servers. Tabs are
//! Servers, SSH keys, Locations, DNS, Account, and Logs. On Servers the
//! actions are Create server, On, Off, Reboot, Rebuild, Terminate, and
//! Cancel. The selected server also has Jobs, Address, and Bandwidth.
//! Each action opens its own window. The Logs tab shows the same kind of
//! status lines `rnatui` keeps in its log pane.
//!
//! Create server and Rebuild pick plan, location, image, and SSH key from
//! the catalog `rnatui` loads (`Plan::list`, `Location::list`, `Image::list`,
//! `SSHKeys::list`). The menu stays inside the popup. Cancel's `cancel_type`
//! is Immediate or End of Billing Period, and agree sends `true`. Record
//! type offers the names in `rnatui`'s hint and still accepts another type.
//! New key can read a public key file.
//!
//! The window follows the desktop light/dark setting. On Linux an explicit
//! GNOME `org.gnome.desktop.interface color-scheme` (`prefer-dark` or
//! `prefer-light`) wins. `default` follows the XDG portal
//! `org.freedesktop.appearance` `color-scheme` (`1` dark, `2` light, `0` no
//! preference) through the `dark-light` crate. That crate reads
//! `AppleInterfaceStyle` on macOS and `AppsUseLightTheme` on Windows.
//!
//! `API_KEY` is the credential `rnacli` and `rnatui` already read. Configure,
//! at the top right, shows that value and writes it either into the shell rc
//! files this account uses or into `~/.config/rnadesk/conf.yaml`. The first
//! launch with no key opens that window and stays there until the key is
//! saved. Later launches use `API_KEY` when it is set, and the yaml file when
//! it is not. `API_ADDRESS` is optional and defaults to
//! `https://vapi2.netactuate.com/api/`.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use iced::advanced::widget::operation::{Focusable, Operation, Outcome};
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::{Overlay, Widget, layout, overlay};
use iced::font::{Family, Font, Weight};
use iced::futures::{SinkExt, Stream};
use iced::widget::button::{self as button_style, Status as ButtonStatus};
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, pane_grid,
    radio, row, scrollable, text, text_input,
};
use iced::{
    Background, Border, Element, Length, Point, Rectangle, Size, Subscription,
    Task, Theme, Vector, alignment, border, event, mouse, window,
};
use rnaapi::NaClient;
use rnaapi::endpoints::{
    CancelPackage, DedicatedAction, DeleteServer, Details, IPv4, IPv6, Image,
    Invoices, Location, MetalServer, MonthlyBw, Package, Plan, Record,
    RecordBody, RecordUpdate, SSHKeys, Server, ServerBuildRequest, ServerPower,
    Sizes, SrvJob, SrvStatus, SshKeyBody, Zone, ZoneBody,
};

mod credential;
mod startup;

fn main() -> iced::Result {
    iced::daemon(App::title, App::update, App::view)
        .theme(App::theme)
        .style(appearance)
        .subscription(App::subscription)
        .run_with(App::boot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabId {
    Servers,
    SshKeys,
    Locations,
    Dns,
    Account,
    Logs,
}

impl TabId {
    fn label(self) -> &'static str {
        match self {
            TabId::Servers => "Servers",
            TabId::SshKeys => "SSH keys",
            TabId::Locations => "Locations",
            TabId::Dns => "DNS",
            TabId::Account => "Account",
            TabId::Logs => "Logs",
        }
    }

    const ALL: [TabId; 6] = [
        TabId::Servers,
        TabId::SshKeys,
        TabId::Locations,
        TabId::Dns,
        TabId::Account,
        TabId::Logs,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaneId {
    Jobs,
    Address,
    Bandwidth,
}

impl PaneId {
    fn label(self) -> &'static str {
        match self {
            PaneId::Jobs => "Jobs",
            PaneId::Address => "Address",
            PaneId::Bandwidth => "Bandwidth",
        }
    }

    const ALL: [PaneId; 3] = [PaneId::Jobs, PaneId::Address, PaneId::Bandwidth];
}

#[derive(Clone, Debug)]
struct DeskServer {
    kind: &'static str,
    kind_command: &'static str,
    mbpkgid: u32,
    fqdn: String,
    state: String,
    status: String,
    ip: String,
    location: String,
    ipv6: String,
    uptime: String,
    os_id: Option<u32>,
    os_name: String,
    cpu: String,
    ram: String,
    metal_id: Option<u32>,
}

#[derive(Clone, Debug)]
struct KeyRow {
    id: u32,
    name: String,
    fingerprint: String,
}

#[derive(Clone, Debug)]
struct LocRow {
    id: u32,
    name: String,
    continent: String,
    iata: String,
}

#[derive(Clone, Debug)]
struct ZoneListRow {
    id: u32,
    name: String,
    zone_type: String,
}

#[derive(Clone, Debug, Default)]
struct Detail {
    title: String,
    subtitle: String,
    fields: Vec<(String, String)>,
    sections: Vec<(String, Vec<String>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    List,
    Detail,
}

#[derive(Clone, Debug)]
struct LogLine {
    error: bool,
    text: String,
}

struct App {
    theme: Theme,
    panes: pane_grid::State<Side>,
    main: window::Id,
    window_width: f32,
    popups: HashMap<window::Id, DeskPrompt>,
    /// Where the main window was when each popup opened. Cancel puts it back.
    return_to: HashMap<window::Id, Place>,
    log: Vec<LogLine>,
    host: String,
    banner: String,
    banner_error: bool,
    client: Option<Arc<NaClient>>,
    tab: TabId,
    pane: PaneId,
    servers: Vec<DeskServer>,
    server: Option<usize>,
    jobs: Vec<Vec<String>>,
    addresses: Vec<Vec<String>>,
    bandwidth: Vec<Vec<String>>,
    keys: Vec<KeyRow>,
    key: Option<usize>,
    locations: Vec<LocRow>,
    location: Option<usize>,
    location_detail: Option<Detail>,
    zones: Vec<ZoneListRow>,
    zone: Option<usize>,
    zone_detail: Option<Detail>,
    account: Option<Detail>,
    /// Current API key. Empty until launch finds one or Configure saves one.
    api_key: String,
    /// Destination of the last save. Absent until Dennis chooses one.
    destination: Option<credential::Store>,
    configure: Option<ConfigureWindow>,
    /// A list reload is in flight. The 10 second tick does not start another.
    servers_loading: bool,
    keys_loading: bool,
    locations_loading: bool,
    zones_loading: bool,
    account_loading: bool,
}

#[derive(Debug, Clone)]
enum Message {
    Boot(Result<Boot, String>),
    Scheme(Theme),
    Tab(TabId),
    Pane(PaneId),
    Server(usize),
    ServerPane(Result<PaneData, String>),
    Key(usize),
    /// The bool is quiet: a background refresh keeps the selection and the log.
    Keys(Result<Vec<KeyRow>, String>, bool),
    Location(usize),
    Locations(Result<Vec<LocRow>, String>, bool),
    LocationDetail(Result<Detail, String>),
    Zone(usize),
    Zones(Result<Vec<ZoneListRow>, String>, bool),
    ZoneDetail(Result<Detail, String>),
    Account(Result<Detail, String>, bool),
    ServerList(Result<Vec<DeskServer>, String>),
    RefreshLists,
    /// Tab or Shift+Tab inside a popup form. `forward` is Tab.
    CycleFields {
        window: window::Id,
        forward: bool,
    },
    /// A click landed on a form field. The index is that field.
    FieldFocused(window::Id, usize),
    /// Space or Enter on the focused radio, or Space on a closed menu.
    /// `open_menu` is Space. Enter only selects a Configure radio, so a
    /// menu's own Enter (accept the highlighted row) is left alone.
    FormActivate {
        window: window::Id,
        open_menu: bool,
    },
    /// The focus operation has been applied. iced 0.13 does not redraw
    /// after a widget operation, so this message exists to paint the caret.
    FocusPainted,
    Command(&'static str),
    PromptInput(window::Id, usize, String),
    ChoiceOpen(window::Id, usize),
    ChoiceQuery(window::Id, usize, String),
    ChoiceAccept(window::Id, usize),
    ChoiceClose(window::Id, usize),
    ChoicePicked(window::Id, usize, Choice),
    Catalog(window::Id, Catalog),
    PickKey(window::Id),
    KeyFile(window::Id, Result<Option<String>, String>),
    PromptSubmit(window::Id),
    DismissPopup(window::Id),
    CommandDone(window::Id, Result<String, String>),
    PopupOpened(window::Id),
    WindowClosed(window::Id),
    PaneResized(pane_grid::ResizeEvent),
    WindowSized(window::Id, iced::Size),
    /// The window was mapped. The main window ends GNOME's startup sequence.
    WindowMapped(window::Id),
    StartupSignaled,
    Configure,
    ConfigureDraft(DraftKey),
    ConfigureStore(credential::Store),
    ConfigureSave,
    CloseRequested(window::Id),
}

/// Text from the Configure field. Debug output does not include the secret.
#[derive(Clone)]
struct DraftKey(String);

impl std::fmt::Debug for DraftKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("DraftKey")
    }
}

#[derive(Clone)]
struct Boot {
    host: String,
    client: Arc<NaClient>,
    servers: Vec<DeskServer>,
}

impl std::fmt::Debug for Boot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Boot")
            .field("host", &self.host)
            .field("servers", &self.servers.len())
            .finish()
    }
}

#[derive(Clone, Debug)]
struct PaneData {
    mbpkgid: u32,
    status: Option<String>,
    jobs: Vec<Vec<String>>,
    addresses: Vec<Vec<String>>,
    bandwidth: Vec<Vec<String>>,
}

impl App {
    fn title(&self, window: window::Id) -> String {
        if self
            .configure
            .as_ref()
            .is_some_and(|configure| configure.id == window)
        {
            return "Configure".to_string();
        }
        self.popups
            .get(&window)
            .map(|prompt| prompt.title.clone())
            .unwrap_or_else(|| "rnadesk".to_string())
    }

    fn theme(&self, _window: window::Id) -> Theme {
        self.theme.clone()
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            Subscription::run(scheme_stream),
            event::listen_with(window_sized_event),
            event::listen_with(window_mapped_event),
            event::listen_with(escape_event),
            event::listen_with(tab_event),
            window::close_events().map(Message::WindowClosed),
            window::close_requests().map(Message::CloseRequested),
            iced::time::every(LIST_REFRESH).map(|_| Message::RefreshLists),
        ])
    }

    fn boot() -> (Self, Task<Message>) {
        let loaded = credential::resolve();
        let api_key = loaded.api_key.unwrap_or_default();
        if !api_key.is_empty() {
            credential::export_process_key(&api_key);
        }
        let destination = loaded.destination;
        let configure_error = loaded.error;
        let (main, open_main) = window::open(main_window());
        let mut tasks = vec![open_main.map(Message::PopupOpened)];
        let configure = if api_key.is_empty() {
            let (mut window, open) =
                spawn_configure(String::new(), destination, true);
            if let Some(err) = configure_error {
                window.error = err;
            }
            tasks.push(open);
            Some(window)
        } else {
            tasks.push(Task::perform(load_boot(), Message::Boot));
            None
        };
        (
            Self {
                theme: system_theme(),
                panes: desk_panes(0.42),
                main,
                window_width: 1120.0,
                popups: HashMap::new(),
                return_to: HashMap::new(),
                log: Vec::new(),
                host: api_host(&loaded.api_url),
                banner: String::new(),
                banner_error: false,
                client: None,
                tab: TabId::Servers,
                pane: PaneId::Jobs,
                servers: Vec::new(),
                server: None,
                jobs: Vec::new(),
                addresses: Vec::new(),
                bandwidth: Vec::new(),
                keys: Vec::new(),
                key: None,
                locations: Vec::new(),
                location: None,
                location_detail: None,
                zones: Vec::new(),
                zone: None,
                zone_detail: None,
                account: None,
                api_key,
                destination,
                configure,
                servers_loading: false,
                keys_loading: false,
                locations_loading: false,
                zones_loading: false,
                account_loading: false,
            },
            Task::batch(tasks),
        )
    }

    fn remember(&mut self, text: impl Into<String>, error: bool) {
        let text = push_log(&mut self.log, text.into(), error);
        if text.is_empty() {
            return;
        }
        self.banner = text;
        self.banner_error = error;
    }

    fn remember_quiet(&mut self, text: impl Into<String>) {
        let _ = push_log(&mut self.log, text.into(), false);
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Scheme(theme) => {
                if self.theme != theme {
                    self.theme = theme;
                }
                Task::none()
            }
            Message::Boot(result) => match result {
                Ok(boot) => {
                    self.host = boot.host;
                    self.client = Some(boot.client);
                    self.servers = boot.servers;
                    self.server = self.servers.first().map(|_| 0);
                    self.remember_quiet(loaded_line(
                        "servers",
                        self.servers.len(),
                    ));
                    self.load_selected_server()
                }
                Err(err) => {
                    self.remember(err, true);
                    Task::none()
                }
            },
            Message::Tab(tab) => {
                self.tab = tab;
                match tab {
                    TabId::Servers => self.load_selected_server(),
                    TabId::SshKeys
                        if self.client.is_some()
                            && self.keys.is_empty()
                            && !self.keys_loading =>
                    {
                        self.keys_loading = true;
                        self.fetch(load_keys, |result| {
                            Message::Keys(result, false)
                        })
                    }
                    TabId::Locations
                        if self.client.is_some()
                            && self.locations.is_empty()
                            && !self.locations_loading =>
                    {
                        self.locations_loading = true;
                        self.fetch(load_locations, |result| {
                            Message::Locations(result, false)
                        })
                    }
                    TabId::Dns
                        if self.client.is_some()
                            && self.zones.is_empty()
                            && !self.zones_loading =>
                    {
                        self.zones_loading = true;
                        self.fetch(load_zones, |result| {
                            Message::Zones(result, false)
                        })
                    }
                    TabId::Account
                        if self.client.is_some()
                            && self.account.is_none()
                            && !self.account_loading =>
                    {
                        self.account_loading = true;
                        self.fetch(load_account, |result| {
                            Message::Account(result, false)
                        })
                    }
                    _ => Task::none(),
                }
            }
            Message::Pane(pane) => {
                self.pane = pane;
                Task::none()
            }
            Message::Server(index) => {
                self.server = Some(index);
                self.jobs.clear();
                self.addresses.clear();
                self.bandwidth.clear();
                self.load_selected_server()
            }
            Message::ServerPane(result) => {
                match result {
                    Ok(data) => {
                        if self.selected_server().is_some_and(|server| {
                            server.mbpkgid == data.mbpkgid
                        }) {
                            if let Some(status) = data.status
                                && let Some(index) = self.server
                                && let Some(server) =
                                    self.servers.get_mut(index)
                            {
                                server.status = status;
                            }
                            self.jobs = data.jobs;
                            self.addresses = data.addresses;
                            self.bandwidth = data.bandwidth;
                            self.remember_quiet(format!(
                                "server {} loaded",
                                data.mbpkgid
                            ));
                        }
                    }
                    Err(err) => self.remember(err, true),
                }
                Task::none()
            }
            Message::Key(index) => {
                self.key = Some(index);
                Task::none()
            }
            Message::Keys(result, quiet) => {
                self.keys_loading = false;
                self.apply_keys(result, quiet);
                Task::none()
            }
            Message::Location(index) => {
                self.location = Some(index);
                self.location_detail = None;
                let Some(id) = self.locations.get(index).map(|row| row.id)
                else {
                    return Task::none();
                };
                self.fetch(
                    move |client| load_location(client, id),
                    Message::LocationDetail,
                )
            }
            Message::Locations(result, quiet) => {
                self.locations_loading = false;
                self.apply_locations(result, quiet)
            }
            Message::LocationDetail(result) => {
                match result {
                    Ok(detail) => self.location_detail = Some(detail),
                    Err(err) => self.remember(err, true),
                }
                Task::none()
            }
            Message::Zone(index) => {
                self.zone = Some(index);
                self.zone_detail = None;
                let Some(id) = self.zones.get(index).map(|row| row.id) else {
                    return Task::none();
                };
                self.fetch(
                    move |client| load_zone(client, id),
                    Message::ZoneDetail,
                )
            }
            Message::Zones(result, quiet) => {
                self.zones_loading = false;
                self.apply_zones(result, quiet)
            }
            Message::ZoneDetail(result) => {
                match result {
                    Ok(detail) => {
                        let id = self.selected_zone().map(|zone| zone.id);
                        self.zone_detail = Some(detail);
                        if let Some(id) = id {
                            self.remember_quiet(format!("zone {id} loaded"));
                        }
                    }
                    Err(err) => self.remember(err, true),
                }
                Task::none()
            }
            Message::Account(result, quiet) => {
                self.account_loading = false;
                self.apply_account(result, quiet);
                Task::none()
            }
            Message::ServerList(result) => {
                self.servers_loading = false;
                match result {
                    Ok(rows) => self.apply_server_rows(rows),
                    Err(err) => {
                        self.note_list_error(err, true);
                        Task::none()
                    }
                }
            }
            Message::RefreshLists => self.refresh_visible_list(),
            Message::CycleFields { window, forward } => {
                self.cycle_popup_fields(window, forward)
            }
            Message::FieldFocused(id, index) => self.field_focused(id, index),
            Message::FormActivate { window, open_menu } => {
                self.activate_focused(window, open_menu)
            }
            Message::FocusPainted => Task::none(),
            Message::Command(label) => self.open_command(label),
            Message::PromptInput(id, index, value) => {
                if let Some(prompt) = self.popups.get_mut(&id) {
                    if let Some(field) = prompt.fields.get_mut(index) {
                        if matches!(field.kind, FieldKind::Text) {
                            field.value = value;
                        }
                    }
                }
                Task::none()
            }
            Message::ChoiceOpen(id, index) => {
                if let Some(prompt) = self.popups.get_mut(&id) {
                    prompt.focus = index;
                    for (slot, field) in prompt.fields.iter_mut().enumerate() {
                        if let FieldKind::Menu { open, query, .. } =
                            &mut field.kind
                        {
                            if slot == index {
                                *open = true;
                                query.clear();
                            } else {
                                *open = false;
                            }
                        }
                    }
                }
                focus_input(choice_input_id(id, index))
            }
            Message::ChoiceQuery(id, index, text) => {
                if let Some(prompt) = self.popups.get_mut(&id) {
                    if let Some(field) = prompt.fields.get_mut(index) {
                        let free = match &mut field.kind {
                            FieldKind::Menu {
                                query,
                                free_text,
                                picked,
                                ..
                            } => {
                                *query = text.clone();
                                if *free_text {
                                    *picked = None;
                                }
                                *free_text
                            }
                            FieldKind::Text => false,
                        };
                        if free {
                            field.value = text;
                        }
                    }
                }
                Task::none()
            }
            Message::ChoiceAccept(id, index) => {
                let choice = self.popups.get(&id).and_then(|prompt| {
                    let field = prompt.fields.get(index)?;
                    let FieldKind::Menu {
                        options,
                        query,
                        loaded,
                        ..
                    } = &field.kind
                    else {
                        return None;
                    };
                    if !*loaded {
                        return None;
                    }
                    filter_choices(options, query).into_iter().next().cloned()
                });
                if let Some(choice) = choice {
                    return self
                        .update(Message::ChoicePicked(id, index, choice));
                }
                self.update(Message::ChoiceClose(id, index))
            }
            Message::ChoiceClose(id, index) => {
                if let Some(prompt) = self.popups.get_mut(&id) {
                    if let Some(field) = prompt.fields.get_mut(index) {
                        if let FieldKind::Menu { open, .. } = &mut field.kind {
                            *open = false;
                        }
                    }
                }
                Task::none()
            }
            Message::ChoicePicked(id, index, choice) => {
                if let Some(prompt) = self.popups.get_mut(&id) {
                    if let Some(field) = prompt.fields.get_mut(index) {
                        field.value = choice.value.clone();
                        if let FieldKind::Menu {
                            options,
                            picked,
                            open,
                            query,
                            ..
                        } = &mut field.kind
                        {
                            *picked = options
                                .iter()
                                .position(|item| item.value == choice.value);
                            *open = false;
                            query.clear();
                        }
                    }
                }
                Task::none()
            }
            Message::Catalog(id, catalog) => {
                self.apply_catalog(id, catalog);
                Task::none()
            }
            Message::PickKey(id) => {
                Task::perform(pick_key_file(), move |result| {
                    Message::KeyFile(id, result)
                })
            }
            Message::KeyFile(id, result) => {
                match result {
                    Ok(None) => {}
                    Ok(Some(text)) => {
                        if let Some(prompt) = self.popups.get_mut(&id) {
                            if let Some(field) = prompt
                                .fields
                                .iter_mut()
                                .find(|field| field.label == "public key")
                            {
                                field.value = text;
                            }
                        }
                    }
                    Err(err) => self.fail_popup(id, err),
                }
                Task::none()
            }
            Message::DismissPopup(id) => {
                if self
                    .configure
                    .as_ref()
                    .is_some_and(|configure| configure.id == id)
                {
                    return self.dismiss_configure();
                }
                self.dismiss_popup(id)
            }
            Message::PromptSubmit(id) => self.submit_prompt(id),
            Message::CommandDone(id, result) => {
                // A dismissed popup drops the result so the main window stays.
                if self.popups.remove(&id).is_none() {
                    self.return_to.remove(&id);
                    return Task::none();
                }
                self.return_to.remove(&id);
                let error = result.is_err();
                let line = match result {
                    Ok(line) => line,
                    Err(err) => err,
                };
                self.remember(line, error);
                window::close(id)
            }
            Message::PopupOpened(id) => self.focus_opened_popup(id),
            Message::WindowClosed(id) => {
                if id == self.main {
                    return iced::exit();
                }
                if self
                    .configure
                    .as_ref()
                    .is_some_and(|configure| configure.id == id)
                {
                    return self.reopen_required_configure(id);
                }
                self.dismiss_closed_popup(id);
                Task::none()
            }
            Message::CloseRequested(id) => {
                // The main window's X is delivered here because that window
                // sets `exit_on_close_request` to false. Exit the daemon so
                // `main` returns. A popup's X still closes only that window:
                // popups keep `exit_on_close_request`, so iced closes them
                // and `WindowClosed` restores the main view. Configure's X
                // dismisses that window when the key is already saved.
                if id == self.main {
                    return iced::exit();
                }
                if self
                    .configure
                    .as_ref()
                    .is_some_and(|configure| configure.id == id)
                {
                    return self.dismiss_configure();
                }
                self.dismiss_popup(id)
            }
            Message::Configure => self.open_configure(),
            Message::ConfigureDraft(draft) => {
                let Some(configure) = self.configure.as_mut() else {
                    return Task::none();
                };
                configure.draft = draft.0;
                configure.error.clear();
                Task::none()
            }
            Message::ConfigureStore(store) => {
                if let Some(configure) = &mut self.configure {
                    configure.destination = Some(store);
                    configure.error.clear();
                }
                Task::none()
            }
            Message::ConfigureSave => self.save_configure(),
            Message::PaneResized(event) => {
                apply_pane_resize(&mut self.panes, event.split, event.ratio);
                Task::none()
            }
            Message::WindowSized(id, size) => {
                if id == self.main && size.width > 1.0 {
                    self.window_width = size.width;
                }
                Task::none()
            }
            Message::WindowMapped(id) => {
                if id != self.main {
                    return Task::none();
                }
                window::run_with_handle(id, startup::complete)
                    .map(|_| Message::StartupSignaled)
            }
            Message::StartupSignaled => Task::none(),
        }
    }

    fn load_selected_server(&self) -> Task<Message> {
        let Some(server) = self.selected_server() else {
            return Task::none();
        };
        let mbpkgid = server.mbpkgid;
        let metal_id = server.metal_id;
        let is_virtual = server.kind == "virtual";
        self.fetch(
            move |client| {
                load_server_panes(client, mbpkgid, metal_id, is_virtual)
            },
            Message::ServerPane,
        )
    }

    fn selected_server(&self) -> Option<&DeskServer> {
        self.server.and_then(|index| self.servers.get(index))
    }

    fn selected_key(&self) -> Option<&KeyRow> {
        self.key.and_then(|index| self.keys.get(index))
    }

    fn selected_zone(&self) -> Option<&ZoneListRow> {
        self.zone.and_then(|index| self.zones.get(index))
    }

    fn open_command(&mut self, label: &'static str) -> Task<Message> {
        let server = self.selected_server().cloned();
        let key = self.selected_key().cloned();
        let zone = self.selected_zone().cloned();
        let need_server = matches!(
            label,
            "On" | "Off" | "Reboot" | "Rebuild" | "Terminate" | "Cancel"
        );
        if need_server && server.is_none() {
            self.remember("Select a server first", true);
            return Task::none();
        }
        if matches!(label, "Update" | "Delete") && key.is_none() {
            self.remember("Select an SSH key first", true);
            return Task::none();
        }
        if matches!(
            label,
            "Delete zone" | "New record" | "Update record" | "Delete record"
        ) && zone.is_none()
        {
            self.remember("Select a zone first", true);
            return Task::none();
        }
        let prompt = match label {
            "On" | "Off" | "Reboot" => {
                let server = server.unwrap();
                let verb = match label {
                    "On" => "on",
                    "Off" => "off",
                    _ => "reboot",
                };
                DeskPrompt {
                    title: format!("{label}  {}", server.fqdn),
                    submit: label,
                    fields: vec![prompt_field("force", "")],
                    error: String::new(),
                    action: DeskAction::Power {
                        verb,
                        mbpkgid: server.mbpkgid,
                        is_virtual: server.kind == "virtual",
                    },
                    focus: 0,
                }
            }
            "Create server" => build_server_prompt(
                "Create server",
                "Create server",
                DeskAction::CreateServer,
            ),
            "Rebuild" => {
                let server = server.unwrap();
                build_server_prompt(
                    format!("Rebuild  {}", server.fqdn),
                    "Rebuild",
                    DeskAction::Rebuild {
                        mbpkgid: server.mbpkgid,
                        fqdn: server.fqdn.clone(),
                    },
                )
            }
            "Terminate" => {
                let server = server.unwrap();
                DeskPrompt {
                    title: format!("Terminate  {}", server.fqdn),
                    submit: "Terminate",
                    fields: vec![prompt_field("hostname", "")],
                    error: String::new(),
                    action: DeskAction::DeleteServer {
                        mbpkgid: server.mbpkgid,
                        fqdn: server.fqdn,
                    },
                    focus: 0,
                }
            }
            "Cancel" => {
                let server = server.unwrap();
                DeskPrompt {
                    title: format!("Cancel  {}", server.fqdn),
                    submit: "Cancel package",
                    fields: vec![
                        prompt_field("hostname", ""),
                        menu_field(
                            "cancel_type",
                            [
                                "Immediate",
                                "End of Billing Period",
                            ]
                            .into_iter()
                            .map(|value| Choice {
                                label: value.to_string(),
                                value: value.to_string(),
                            })
                            .collect(),
                            false,
                        ),
                        menu_field(
                            "agree",
                            vec![Choice {
                                label: "I understand that my server and its data will be destroyed.".into(),
                                value: "true".into(),
                            }],
                            false,
                        ),
                    ],
                    error: String::new(),
                    action: DeskAction::CancelServer {
                        mbpkgid: server.mbpkgid,
                        fqdn: server.fqdn,
                    },
                    focus: 0,
                }
            }
            "New key" => build_prompt(
                "New key",
                "New key",
                &["name", "public key"],
                DeskAction::NewKey,
            ),
            "Update" => {
                let key = key.unwrap();
                DeskPrompt {
                    title: format!("Update  {}", key.name),
                    submit: "Update",
                    fields: vec![
                        prompt_field("name", &key.name),
                        prompt_field("public key", ""),
                    ],
                    error: String::new(),
                    action: DeskAction::UpdateKey { id: key.id },
                    focus: 0,
                }
            }
            "Delete" => {
                let key = key.unwrap();
                DeskPrompt {
                    title: format!("Delete  {}", key.name),
                    submit: "Delete",
                    fields: Vec::new(),
                    error: String::new(),
                    action: DeskAction::DeleteKey {
                        id: key.id,
                        name: key.name,
                    },
                    focus: 0,
                }
            }
            "New zone" => DeskPrompt {
                title: "New zone".into(),
                submit: "New zone",
                fields: vec![
                    prompt_field("name", ""),
                    prompt_field("type", "NATIVE"),
                    prompt_field("ip", ""),
                ],
                error: String::new(),
                action: DeskAction::CreateZone,
                focus: 0,
            },
            "Delete zone" => {
                let zone = zone.unwrap();
                DeskPrompt {
                    title: format!("Delete zone  {}", zone.name),
                    submit: "Delete zone",
                    fields: Vec::new(),
                    error: String::new(),
                    action: DeskAction::DeleteZone {
                        id: zone.id,
                        name: zone.name,
                    },
                    focus: 0,
                }
            }
            "New record" => {
                let zone = zone.unwrap();
                record_prompt(
                    format!("New record  {}", zone.name),
                    "New record",
                    false,
                    DeskAction::CreateRecord {
                        domain_id: i64::from(zone.id),
                        zone: zone.name.clone(),
                    },
                )
            }
            "Update record" => {
                let zone = zone.unwrap();
                record_prompt(
                    format!("Update record  {}", zone.name),
                    "Update record",
                    true,
                    DeskAction::UpdateRecord {
                        domain_id: i64::from(zone.id),
                        zone: zone.name.clone(),
                    },
                )
            }
            "Delete record" => {
                let zone = zone.unwrap();
                DeskPrompt {
                    title: format!("Delete record  {}", zone.name),
                    submit: "Delete record",
                    fields: vec![prompt_field("id", "")],
                    error: String::new(),
                    action: DeskAction::DeleteRecord { zone: zone.name },
                    focus: 0,
                }
            }
            _ => return Task::none(),
        };
        self.open_popup(prompt)
    }

    fn open_popup(&mut self, prompt: DeskPrompt) -> Task<Message> {
        let load = matches!(
            prompt.action,
            DeskAction::CreateServer | DeskAction::Rebuild { .. }
        );
        let place = self.capture_place();
        let (id, open) = window::open(popup_window(prompt.fields.len()));
        self.popups.insert(id, prompt);
        self.return_to.insert(id, place);
        let opened = open.map(Message::PopupOpened);
        if load {
            if let Some(client) = self.client.clone() {
                return Task::batch([
                    opened,
                    Task::perform(load_catalog(client), move |catalog| {
                        Message::Catalog(id, catalog)
                    }),
                ]);
            }
        }
        opened
    }

    fn apply_catalog(&mut self, id: window::Id, catalog: Catalog) {
        let Some(prompt) = self.popups.get_mut(&id) else {
            return;
        };
        if !catalog.errors.is_empty() {
            prompt.error = catalog.errors.join("  ");
        }
        for field in &mut prompt.fields {
            let options = match field.label.as_str() {
                "plan" => catalog.plans.clone(),
                "location" => catalog.locations.clone(),
                "image" => catalog.images.clone(),
                "ssh key" => catalog.keys.clone(),
                _ => continue,
            };
            field.kind = FieldKind::Menu {
                options,
                picked: None,
                free_text: false,
                open: false,
                query: String::new(),
                loaded: true,
            };
            field.value.clear();
        }
    }

    fn capture_place(&self) -> Place {
        let split = match self.panes.layout() {
            pane_grid::Node::Split { ratio, .. } => *ratio,
            pane_grid::Node::Pane(_) => 0.42,
        };
        Place {
            tab: self.tab,
            pane: self.pane,
            server: self.server,
            key: self.key,
            location: self.location,
            zone: self.zone,
            split,
            banner: self.banner.clone(),
            banner_error: self.banner_error,
        }
    }

    fn restore_place(&mut self, place: Place) {
        restore_navigation(
            &mut self.tab,
            &mut self.pane,
            &mut self.server,
            &mut self.key,
            &mut self.location,
            &mut self.zone,
            &mut self.banner,
            &mut self.banner_error,
            &mut self.panes,
            &place,
        );
    }

    fn dismiss_popup(&mut self, id: window::Id) -> Task<Message> {
        if id == self.main || self.popups.remove(&id).is_none() {
            return Task::none();
        }
        if let Some(place) = self.return_to.remove(&id) {
            self.restore_place(place);
        }
        window::close(id)
    }

    fn dismiss_closed_popup(&mut self, id: window::Id) {
        let was_open = self.popups.remove(&id).is_some();
        let place = self.return_to.remove(&id);
        if was_open {
            if let Some(place) = place {
                self.restore_place(place);
            }
        }
    }

    fn open_configure(&mut self) -> Task<Message> {
        if let Some(configure) = &self.configure {
            return window::gain_focus(configure.id);
        }
        let place = self.capture_place();
        let required = self.api_key.is_empty();
        let (window, open) =
            spawn_configure(self.api_key.clone(), self.destination, required);
        if !required {
            self.return_to.insert(window.id, place);
        }
        self.configure = Some(window);
        open
    }

    fn dismiss_configure(&mut self) -> Task<Message> {
        let Some(configure) = &self.configure else {
            return Task::none();
        };
        if configure.required {
            return Task::none();
        }
        let id = configure.id;
        self.configure = None;
        if let Some(place) = self.return_to.remove(&id) {
            self.restore_place(place);
        }
        window::close(id)
    }

    /// A required Configure window closed without a save. Open it again.
    fn reopen_required_configure(&mut self, id: window::Id) -> Task<Message> {
        let required = self
            .configure
            .as_ref()
            .is_some_and(|configure| configure.required);
        let draft = self
            .configure
            .as_ref()
            .map(|configure| configure.draft.clone())
            .unwrap_or_default();
        let destination = self
            .configure
            .as_ref()
            .and_then(|configure| configure.destination);
        self.configure = None;
        let place = self.return_to.remove(&id);
        if required {
            let (window, open) =
                spawn_configure(draft, destination.or(self.destination), true);
            self.configure = Some(window);
            return open;
        }
        if let Some(place) = place {
            self.restore_place(place);
        }
        Task::none()
    }

    fn save_configure(&mut self) -> Task<Message> {
        let Some(configure) = self.configure.clone() else {
            return Task::none();
        };
        let key = configure.draft.trim().to_string();
        if key.is_empty() {
            self.set_configure_error("Enter the API key");
            return Task::none();
        }
        let Some(store) = configure.destination else {
            self.set_configure_error("Choose where to save the API key");
            return Task::none();
        };
        let home = match credential::home_dir() {
            Ok(home) => home,
            Err(err) => {
                self.set_configure_error(err);
                return Task::none();
            }
        };
        let shell = credential::login_shell_name();
        if let Err(err) = credential::save(&home, &shell, &key, store) {
            self.set_configure_error(err);
            return Task::none();
        }
        credential::export_process_key(&key);
        self.api_key = key;
        self.destination = Some(store);
        let id = configure.id;
        self.configure = None;
        self.return_to.remove(&id);
        let saved_to = match store {
            credential::Store::Shell => "shell startup files",
            credential::Store::File => "~/.config/rnadesk/conf.yaml",
            credential::Store::Keyring => "the login keyring",
        };
        self.remember(format!("API key saved to {saved_to}"), false);
        Task::batch([
            window::close(id),
            Task::perform(load_boot(), Message::Boot),
        ])
    }

    fn set_configure_error(&mut self, err: impl Into<String>) {
        if let Some(configure) = &mut self.configure {
            configure.error = err.into();
        }
    }

    fn submit_prompt(&mut self, id: window::Id) -> Task<Message> {
        let Some(prompt) = self.popups.get(&id).cloned() else {
            return Task::none();
        };
        if let DeskAction::DeleteRecord { zone } = &prompt.action {
            let record_id = match required_u32(prompt_val(&prompt, "id"), "id")
            {
                Ok(record_id) => record_id,
                Err(err) => {
                    self.fail_popup(id, err);
                    return Task::none();
                }
            };
            self.popups.insert(
                id,
                DeskPrompt {
                    title: format!("Delete record {record_id} in {zone}"),
                    submit: "Delete record",
                    fields: Vec::new(),
                    error: String::new(),
                    action: DeskAction::ConfirmDeleteRecord {
                        id: record_id,
                        name: record_id.to_string(),
                        zone: zone.clone(),
                    },
                    focus: 0,
                },
            );
            return Task::none();
        }
        let Some(client) = self.client.clone() else {
            self.fail_popup(id, "API client is not ready".into());
            return Task::none();
        };
        let fields = prompt
            .fields
            .iter()
            .map(|field| (field.label.clone(), field.value.clone()))
            .collect();
        let action = prompt.action;
        Task::perform(run_action(client, action, fields), move |result| {
            Message::CommandDone(id, result)
        })
    }

    fn fail_popup(&mut self, id: window::Id, err: String) {
        self.remember(err.clone(), true);
        if let Some(prompt) = self.popups.get_mut(&id) {
            prompt.error = err;
        }
    }

    fn fetch<T, F, Fut, W>(&self, load: F, wrap: W) -> Task<Message>
    where
        T: Send + 'static,
        F: FnOnce(Arc<NaClient>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
        W: Fn(Result<T, String>) -> Message + Send + 'static,
    {
        let Some(client) = self.client.clone() else {
            return Task::none();
        };
        Task::perform(load(client), wrap)
    }

    /// Reload the list on the open tab. Servers, SSH keys, locations, DNS,
    /// and account each use the same load function as the first visit.
    /// The log, the open popup, and a field the user is typing in stay put.
    fn refresh_visible_list(&mut self) -> Task<Message> {
        if self.client.is_none() {
            return Task::none();
        }
        match self.tab {
            TabId::Servers if !self.servers_loading => {
                self.servers_loading = true;
                self.fetch(load_server_list, Message::ServerList)
            }
            TabId::SshKeys if !self.keys_loading => {
                self.keys_loading = true;
                self.fetch(load_keys, |result| Message::Keys(result, true))
            }
            TabId::Locations if !self.locations_loading => {
                self.locations_loading = true;
                self.fetch(load_locations, |result| {
                    Message::Locations(result, true)
                })
            }
            TabId::Dns if !self.zones_loading => {
                self.zones_loading = true;
                self.fetch(load_zones, |result| Message::Zones(result, true))
            }
            TabId::Account if !self.account_loading => {
                self.account_loading = true;
                self.fetch(load_account, |result| {
                    Message::Account(result, true)
                })
            }
            _ => Task::none(),
        }
    }

    fn apply_keys(&mut self, result: Result<Vec<KeyRow>, String>, quiet: bool) {
        match result {
            Ok(rows) => {
                let previous = self
                    .key
                    .and_then(|index| self.keys.get(index).map(|row| row.id));
                let saved = saved_row_ids(
                    &self.return_to,
                    |place| place.key,
                    |index| self.keys.get(index).map(|row| row.id),
                );
                self.keys = rows;
                if quiet {
                    self.key =
                        resolve_index(&self.keys, previous, |row| row.id);
                    write_saved_rows(
                        &mut self.return_to,
                        saved,
                        &self.keys,
                        |place| &mut place.key,
                        |row| row.id,
                    );
                } else {
                    self.key = self.keys.first().map(|_| 0);
                    self.remember_quiet(loaded_line(
                        "ssh keys",
                        self.keys.len(),
                    ));
                }
            }
            Err(err) => self.note_list_error(err, quiet),
        }
    }

    fn apply_locations(
        &mut self, result: Result<Vec<LocRow>, String>, quiet: bool,
    ) -> Task<Message> {
        match result {
            Ok(rows) => {
                let previous = self.location.and_then(|index| {
                    self.locations.get(index).map(|row| row.id)
                });
                let saved = saved_row_ids(
                    &self.return_to,
                    |place| place.location,
                    |index| self.locations.get(index).map(|row| row.id),
                );
                self.locations = rows;
                if quiet {
                    self.location =
                        resolve_index(&self.locations, previous, |row| row.id);
                    write_saved_rows(
                        &mut self.return_to,
                        saved,
                        &self.locations,
                        |place| &mut place.location,
                        |row| row.id,
                    );
                    let now = self.location.and_then(|index| {
                        self.locations.get(index).map(|row| row.id)
                    });
                    if now != previous {
                        self.location_detail = None;
                        if let Some(index) = self.location {
                            return self.update(Message::Location(index));
                        }
                    }
                    return Task::none();
                }
                self.location = self.locations.first().map(|_| 0);
                self.remember_quiet(loaded_line(
                    "locations",
                    self.locations.len(),
                ));
                if let Some(index) = self.location {
                    return self.update(Message::Location(index));
                }
                Task::none()
            }
            Err(err) => {
                self.note_list_error(err, quiet);
                Task::none()
            }
        }
    }

    fn apply_zones(
        &mut self, result: Result<Vec<ZoneListRow>, String>, quiet: bool,
    ) -> Task<Message> {
        match result {
            Ok(rows) => {
                let previous = self
                    .zone
                    .and_then(|index| self.zones.get(index).map(|row| row.id));
                let saved = saved_row_ids(
                    &self.return_to,
                    |place| place.zone,
                    |index| self.zones.get(index).map(|row| row.id),
                );
                self.zones = rows;
                if quiet {
                    self.zone =
                        resolve_index(&self.zones, previous, |row| row.id);
                    write_saved_rows(
                        &mut self.return_to,
                        saved,
                        &self.zones,
                        |place| &mut place.zone,
                        |row| row.id,
                    );
                    let now = self.zone.and_then(|index| {
                        self.zones.get(index).map(|row| row.id)
                    });
                    if now != previous {
                        self.zone_detail = None;
                        if let Some(index) = self.zone {
                            return self.update(Message::Zone(index));
                        }
                    }
                    return Task::none();
                }
                self.zone = self.zones.first().map(|_| 0);
                self.remember_quiet(loaded_line("zones", self.zones.len()));
                if let Some(index) = self.zone {
                    return self.update(Message::Zone(index));
                }
                Task::none()
            }
            Err(err) => {
                self.note_list_error(err, quiet);
                Task::none()
            }
        }
    }

    fn apply_account(&mut self, result: Result<Detail, String>, quiet: bool) {
        match result {
            Ok(detail) => {
                self.account = Some(detail);
                if !quiet {
                    self.remember_quiet("account loaded");
                }
            }
            Err(err) => self.note_list_error(err, quiet),
        }
    }

    /// Replace the server list and keep the selected mbpkgid. Jobs, addresses,
    /// and bandwidth stay when that server is still there.
    fn apply_server_rows(&mut self, rows: Vec<DeskServer>) -> Task<Message> {
        let previous = self
            .server
            .and_then(|index| self.servers.get(index).map(|row| row.mbpkgid));
        let saved = saved_row_ids(
            &self.return_to,
            |place| place.server,
            |index| self.servers.get(index).map(|row| row.mbpkgid),
        );
        self.servers = rows;
        self.server = resolve_index(&self.servers, previous, |row| row.mbpkgid);
        write_saved_rows(
            &mut self.return_to,
            saved,
            &self.servers,
            |place| &mut place.server,
            |row| row.mbpkgid,
        );
        let now = self
            .server
            .and_then(|index| self.servers.get(index).map(|row| row.mbpkgid));
        if now != previous {
            self.jobs.clear();
            self.addresses.clear();
            self.bandwidth.clear();
            return self.load_selected_server();
        }
        Task::none()
    }

    fn note_list_error(&mut self, err: String, quiet: bool) {
        if quiet {
            let flat = err.split_whitespace().collect::<Vec<_>>().join(" ");
            if self
                .log
                .last()
                .is_some_and(|line| line.error && line.text == flat)
            {
                return;
            }
        }
        self.remember(err, true);
    }

    fn focus_opened_popup(&self, id: window::Id) -> Task<Message> {
        let paint = if self
            .configure
            .as_ref()
            .is_some_and(|configure| configure.id == id)
        {
            self.focus_configure()
        } else if self.popups.contains_key(&id) {
            self.focus_prompt(id)
        } else {
            return Task::none();
        };
        // The new window has to own the keyboard or Tab stays on the main
        // window. The caret is moved by `focus_input`, then painted.
        Task::batch([window::gain_focus(id), paint])
    }

    fn field_focused(&mut self, id: window::Id, index: usize) -> Task<Message> {
        if let Some(configure) = self.configure.as_mut() {
            if configure.id == id {
                configure.focus = index;
                return if index == 0 {
                    Task::none()
                } else {
                    // The click already left the text caret. Drop it so the
                    // radio ring is the only focused control.
                    blur_inputs()
                };
            }
        }
        if let Some(prompt) = self.popups.get_mut(&id) {
            if index < prompt.fields.len() {
                prompt.focus = index;
            }
        }
        Task::none()
    }

    fn activate_focused(
        &mut self, id: window::Id, open_menu: bool,
    ) -> Task<Message> {
        if let Some(configure) = self.configure.clone() {
            if configure.id == id {
                let store = match configure.focus {
                    1 => Some(credential::Store::Shell),
                    2 => Some(credential::Store::File),
                    3 => Some(credential::Store::Keyring),
                    _ => None,
                };
                return match store {
                    Some(store) => self.update(Message::ConfigureStore(store)),
                    None => Task::none(),
                };
            }
        }
        if !open_menu {
            return Task::none();
        }
        let open = self.popups.get(&id).and_then(|prompt| {
            let field = prompt.fields.get(prompt.focus)?;
            match &field.kind {
                FieldKind::Menu { open: false, .. } => Some(prompt.focus),
                _ => None,
            }
        });
        match open {
            Some(index) => self.update(Message::ChoiceOpen(id, index)),
            None => Task::none(),
        }
    }

    fn cycle_popup_fields(
        &mut self, id: window::Id, forward: bool,
    ) -> Task<Message> {
        if let Some(configure) = self.configure.as_mut() {
            if configure.id == id {
                configure.focus =
                    next_focus(configure.focus, CONFIGURE_FIELDS, forward);
                return self.focus_configure();
            }
        }
        let Some(prompt) = self.popups.get_mut(&id) else {
            return Task::none();
        };
        let len = prompt.fields.len();
        if len == 0 {
            return Task::none();
        }
        let next = next_focus(prompt.focus, len, forward);
        // An open search box is the menu field, not an extra stop. Close it
        // before the index moves so Tab leaves that field.
        let mut closed_a_menu = false;
        for field in &mut prompt.fields {
            if let FieldKind::Menu { open, .. } = &mut field.kind {
                if *open {
                    closed_a_menu = true;
                }
                *open = false;
            }
        }
        // One text field wraps onto itself. Focusing it again sends the
        // caret to the end, so leave it when it is already the focused one.
        if next == prompt.focus && !closed_a_menu {
            return Task::none();
        }
        prompt.focus = next;
        self.focus_prompt(id)
    }

    fn focus_configure(&self) -> Task<Message> {
        let Some(configure) = &self.configure else {
            return Task::none();
        };
        if configure.focus == 0 {
            focus_input(configure_input_id())
        } else {
            blur_inputs()
        }
    }

    fn focus_prompt(&self, id: window::Id) -> Task<Message> {
        let Some(prompt) = self.popups.get(&id) else {
            return Task::none();
        };
        let Some(field) = prompt.fields.get(prompt.focus) else {
            return Task::none();
        };
        match &field.kind {
            FieldKind::Text => focus_input(field_input_id(id, prompt.focus)),
            FieldKind::Menu { open, .. } if *open => {
                focus_input(choice_input_id(id, prompt.focus))
            }
            FieldKind::Menu { .. } => blur_inputs(),
        }
    }

    fn view(&self, window: window::Id) -> Element<'_, Message> {
        if let Some(configure) = &self.configure {
            if configure.id == window {
                return configure_view(configure);
            }
        }
        if window != self.main {
            return match self.popups.get(&window) {
                Some(prompt) => popup_view(window, prompt),
                None => container(column![])
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(window_style)
                    .into(),
            };
        }
        let body = match self.tab {
            TabId::Servers => self.servers_view(),
            TabId::SshKeys => self.keys_view(),
            TabId::Locations => self.locations_view(),
            TabId::Dns => self.zones_view(),
            TabId::Account => self.account_view(),
            TabId::Logs => self.logs_view(),
        };
        let (status, error) = if self.banner.is_empty() {
            (format!("api  {}", self.host), false)
        } else {
            (self.banner.clone(), self.banner_error)
        };
        let mut page =
            column![header_bar(self.tab), horizontal_rule(1)].spacing(0);
        if let Some(commands) = command_strip(self.tab, self.window_width) {
            page = page.push(commands).push(horizontal_rule(1));
        }
        container(
            page.push(body)
                .push(horizontal_rule(1))
                .push(status_bar(status, error))
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(window_style)
        .into()
    }

    fn servers_view(&self) -> Element<'_, Message> {
        let id_w = Length::Fixed(76.0);
        let name_w = Length::Fill;
        let kind_w = Length::Fixed(84.0);
        let state_w = Length::Fixed(92.0);
        let mut list = column![].spacing(0);
        for (index, server) in self.servers.iter().enumerate() {
            list = list.push(record(
                vec![
                    (server.mbpkgid.to_string(), id_w),
                    (server.fqdn.clone(), name_w),
                    (server.kind.to_string(), kind_w),
                    (server.state.clone(), state_w),
                ],
                self.server == Some(index),
                Message::Server(index),
            ));
        }
        if self.servers.is_empty() {
            list = list.push(placeholder("none"));
        }
        let detail = match self.selected_server() {
            Some(server) => column![server_detail(server), pane_switch(self)]
                .spacing(18)
                .width(Length::Fill)
                .into(),
            None => placeholder("Select a server"),
        };
        split_panes(
            &self.panes,
            side_list(
                &[
                    ("mbpkgid", id_w),
                    ("fqdn", name_w),
                    ("kind", kind_w),
                    ("state", state_w),
                ],
                list,
            ),
            detail,
        )
    }

    fn keys_view(&self) -> Element<'_, Message> {
        let name_w = Length::Fill;
        let id_w = Length::Fixed(72.0);
        let mut list = column![].spacing(0);
        for (index, key) in self.keys.iter().enumerate() {
            list = list.push(record(
                vec![(key.name.clone(), name_w), (key.id.to_string(), id_w)],
                self.key == Some(index),
                Message::Key(index),
            ));
        }
        if self.keys.is_empty() {
            list = list.push(placeholder("none"));
        }
        let detail = if let Some(key) =
            self.key.and_then(|index| self.keys.get(index))
        {
            column![
                title_block(&key.name, &format!("ssh key {}", key.id)),
                field("name", &key.name),
                field("id", &key.id.to_string()),
                field("fingerprint", &short_fingerprint(&key.fingerprint)),
            ]
            .spacing(10)
            .into()
        } else {
            title_block("SSH keys", "")
        };
        split_panes(
            &self.panes,
            side_list(&[("name", name_w), ("id", id_w)], list),
            detail,
        )
    }

    fn locations_view(&self) -> Element<'_, Message> {
        let id_w = Length::Fixed(56.0);
        let name_w = Length::Fill;
        let continent_w = Length::Fixed(110.0);
        let mut list = column![].spacing(0);
        for (index, row) in self.locations.iter().enumerate() {
            list = list.push(record(
                vec![
                    (row.id.to_string(), id_w),
                    (row.name.clone(), name_w),
                    (row.continent.clone(), continent_w),
                ],
                self.location == Some(index),
                Message::Location(index),
            ));
        }
        if self.locations.is_empty() {
            list = list.push(placeholder("none"));
        }
        let detail: Element<'_, Message> = self
            .location_detail
            .as_ref()
            .map(|detail| detail_column(detail).into())
            .unwrap_or_else(|| {
                self.location
                    .and_then(|index| self.locations.get(index))
                    .map(|row| {
                        column![
                            title_block(
                                &row.name,
                                &format!("location {}", row.id)
                            ),
                            field("id", &row.id.to_string()),
                            field("name", &row.name),
                            field("iata", &row.iata),
                            field("continent", &row.continent),
                        ]
                        .spacing(10)
                        .into()
                    })
                    .unwrap_or_else(|| placeholder("Select a row"))
            });
        split_panes(
            &self.panes,
            side_list(
                &[("id", id_w), ("name", name_w), ("continent", continent_w)],
                list,
            ),
            detail,
        )
    }

    fn zones_view(&self) -> Element<'_, Message> {
        let id_w = Length::Fixed(56.0);
        let name_w = Length::Fill;
        let type_w = Length::Fixed(88.0);
        let mut list = column![].spacing(0);
        for (index, row) in self.zones.iter().enumerate() {
            list = list.push(record(
                vec![
                    (row.id.to_string(), id_w),
                    (row.name.clone(), name_w),
                    (row.zone_type.clone(), type_w),
                ],
                self.zone == Some(index),
                Message::Zone(index),
            ));
        }
        if self.zones.is_empty() {
            list = list.push(placeholder("none"));
        }
        let detail: Element<'_, Message> = self
            .zone_detail
            .as_ref()
            .map(|detail| detail_column(detail).into())
            .unwrap_or_else(|| {
                self.zone
                    .and_then(|index| self.zones.get(index))
                    .map(|row| {
                        column![
                            title_block(&row.name, &format!("zone {}", row.id)),
                            field("id", &row.id.to_string()),
                            field("name", &row.name),
                            field("type", &row.zone_type),
                        ]
                        .spacing(10)
                        .into()
                    })
                    .unwrap_or_else(|| placeholder("Select a row"))
            });
        split_panes(
            &self.panes,
            side_list(
                &[("id", id_w), ("name", name_w), ("type", type_w)],
                list,
            ),
            detail,
        )
    }

    fn account_view(&self) -> Element<'_, Message> {
        let detail: Element<'_, Message> = self
            .account
            .as_ref()
            .map(|detail| detail_column(detail).into())
            .unwrap_or_else(|| title_block("Account", "account"));
        pane_scroll(detail).style(canvas_style).into()
    }

    fn logs_view(&self) -> Element<'_, Message> {
        let mut lines = column![].spacing(4);
        if self.log.is_empty() {
            lines = lines.push(text("none").size(13).style(hint));
        }
        for line in &self.log {
            let style = if line.error { alarm } else { ok_ink };
            lines = lines.push(text(line.text.clone()).size(13).style(style));
        }
        container(
            scrollable(container(lines).padding(16).width(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .anchor_bottom()
                .direction(iced::widget::scrollable::Direction::Vertical(
                    iced::widget::scrollable::Scrollbar::new()
                        .width(10)
                        .scroller_width(10),
                )),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(canvas_style)
        .into()
    }
}

fn command_strip(tab: TabId, width: f32) -> Option<Element<'static, Message>> {
    let labels: &[&str] = match tab {
        TabId::Servers => &[
            "Create server",
            "On",
            "Off",
            "Reboot",
            "Rebuild",
            "Terminate",
            "Cancel",
        ],
        TabId::SshKeys => &["New key", "Update", "Delete"],
        TabId::Dns => &[
            "New zone",
            "New record",
            "Delete zone",
            "Update record",
            "Delete record",
        ],
        TabId::Locations | TabId::Account | TabId::Logs => &[],
    };
    if labels.is_empty() {
        return None;
    }
    Some(
        container(wrap_commands(labels, width))
            .padding([8.0, 16.0])
            .width(Length::Fill)
            .style(bar_style)
            .into(),
    )
}

fn wrap_commands(
    labels: &[&'static str], width: f32,
) -> Element<'static, Message> {
    let room = (width - 32.0).max(160.0);
    let mut lines: Vec<Vec<&'static str>> = vec![Vec::new()];
    let mut used = 0.0;
    for label in labels {
        let button_width = (label.len() as f32) * 8.0 + 36.0;
        if used > 0.0 && used + button_width > room {
            lines.push(Vec::new());
            used = 0.0;
        }
        lines.last_mut().unwrap().push(*label);
        used += button_width + 8.0;
    }
    column(lines.into_iter().map(|line| {
        row(line.into_iter().map(command_button)).spacing(8).into()
    }))
    .spacing(6)
    .into()
}

fn server_detail(server: &DeskServer) -> Element<'_, Message> {
    let mut lines = column![
        title_block(&server.fqdn, &format!("server {}", server.mbpkgid)),
        field("fqdn", &server.fqdn),
        field("mbpkgid", &server.mbpkgid.to_string()),
        field("kind", &format!("{}  {}", server.kind, server.kind_command),),
        field("state", &server.state),
        field("status", &server.status),
        field("ip", &server.ip),
        field("location", &server.location),
    ]
    .spacing(10);
    if server.kind == "virtual" {
        if !server.uptime.is_empty() {
            lines = lines.push(field("uptime", &server.uptime));
        }
        if !server.ipv6.is_empty() {
            lines = lines.push(field("ipv6", &server.ipv6));
        }
    } else {
        if !server.cpu.is_empty() {
            lines = lines.push(field("cpu", &server.cpu));
        }
        if !server.ram.is_empty() {
            lines = lines.push(field("ram", &server.ram));
        }
        if !server.ipv6.is_empty() {
            lines = lines.push(field("ipv6", &server.ipv6));
        }
    }
    let os = operating_system(server.os_name.as_str(), server.os_id);
    if !os.is_empty() {
        lines = lines.push(field("Operating System", &os));
    }
    lines.into()
}

fn operating_system(name: &str, id: Option<u32>) -> String {
    match (name.is_empty(), id) {
        (false, Some(id)) => format!("{name} [{id}]"),
        (false, None) => name.to_string(),
        (true, Some(id)) => format!("[{id}]"),
        (true, None) => String::new(),
    }
}

fn field(label: &str, value: &str) -> Element<'static, Message> {
    row![
        detail_label(label).width(Length::Fixed(168.0)).style(hint),
        detail_value(value).width(Length::Fill),
    ]
    .spacing(24)
    .padding([8.0, 0.0])
    .align_y(alignment::Vertical::Center)
    .into()
}

fn detail_column(detail: &Detail) -> iced::widget::Column<'_, Message> {
    let mut lines =
        column![title_block(&detail.title, &detail.subtitle)].spacing(10);
    for (label, value) in &detail.fields {
        lines = lines.push(field(label, value));
    }
    for (title, rows) in &detail.sections {
        lines = lines.push(
            container(
                detail_label(&title)
                    .size(13)
                    .font(detail_emphasis())
                    .style(section_label),
            )
            .padding(iced::Padding {
                top: 16.0,
                right: 0.0,
                bottom: 6.0,
                left: 0.0,
            }),
        );
        for row in rows {
            lines = lines.push(value_row(row));
        }
    }
    lines
}

fn short_fingerprint(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 28 {
        return value.to_string();
    }
    let head: String = chars.iter().take(18).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}…{tail}")
}

fn api_host(url: &str) -> String {
    url.trim_end_matches('/')
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .to_string()
}

async fn connect() -> Result<(Arc<NaClient>, String), String> {
    let loaded = credential::resolve();
    let api_key = loaded.api_key.ok_or_else(|| {
        "API_KEY is not set. Enter the API key in Configure.".to_string()
    })?;
    if std::env::var("API_ADDRESS")
        .ok()
        .is_some_and(|address| address.is_empty())
    {
        return Err("API_ADDRESS is set but empty".to_string());
    }
    let host = api_host(&loaded.api_url);
    let client = NaClient::new(api_key, loaded.api_url)
        .await
        .map_err(|err| err.to_string())?;
    Ok((Arc::new(client), host))
}

/// Virtual and dedicated servers, same rows as the first paint in `load_boot`.
/// Both lists have to succeed so a transient failure does not hide a VM.
async fn load_server_list(
    client: Arc<NaClient>,
) -> Result<Vec<DeskServer>, String> {
    let (virtuals, metals, images) = tokio::join!(
        Server::list(&client),
        MetalServer::list(&client),
        Image::list(&client),
    );
    let images = images.unwrap_or_default();
    let virtuals = virtuals.map_err(|err| err.to_string())?;
    let metals = metals.map_err(|err| err.to_string())?;
    let mut servers = Vec::new();
    servers.extend(
        virtuals
            .into_iter()
            .map(|server| virtual_row(server, &images)),
    );
    servers.extend(metals.into_iter().filter_map(metal_row));
    servers.sort_by_key(|server| server.mbpkgid);
    Ok(servers)
}

async fn load_boot() -> Result<Boot, String> {
    let (client, host) = connect().await?;
    let (virtuals, metals, images) = tokio::join!(
        Server::list(&client),
        MetalServer::list(&client),
        Image::list(&client),
    );
    let images = images.unwrap_or_default();
    let mut servers = Vec::new();
    if let Ok(rows) = virtuals {
        servers.extend(
            rows.into_iter().map(|server| virtual_row(server, &images)),
        );
    }
    if let Ok(rows) = metals {
        servers.extend(rows.into_iter().filter_map(metal_row));
    }
    servers.sort_by_key(|server| server.mbpkgid);
    Ok(Boot {
        host,
        client,
        servers,
    })
}

fn virtual_row(server: Server, images: &[Image]) -> DeskServer {
    let os_name = images
        .iter()
        .find(|image| image.id == server.os_id)
        .and_then(|image| image.os.clone())
        .unwrap_or_default();
    DeskServer {
        kind: "virtual",
        kind_command: "power-virt",
        mbpkgid: server.mbpkgid,
        fqdn: fallback(&server.fqdn, "(no name)"),
        state: fallback(
            server.state.as_deref().unwrap_or(""),
            server.status.as_deref().unwrap_or(""),
        ),
        status: server.status.unwrap_or_default(),
        ip: server.ip,
        location: server.city,
        ipv6: server.ipv6.unwrap_or_default(),
        uptime: server.uptime.unwrap_or_default(),
        os_id: Some(server.os_id),
        os_name,
        cpu: String::new(),
        ram: String::new(),
        metal_id: None,
    }
}

fn metal_row(server: MetalServer) -> Option<DeskServer> {
    let mbpkgid = u32::try_from(server.mbpkgid).ok().filter(|id| *id > 0)?;
    Some(DeskServer {
        kind: "dedicated",
        kind_command: "power-ded",
        mbpkgid,
        fqdn: fallback(&server.hostname, "(no name)"),
        state: fallback(&server.package_status, "unknown"),
        status: server.package_status,
        ip: server.primary_ip,
        location: server.location,
        ipv6: server.primary_ipv6.unwrap_or_default(),
        uptime: String::new(),
        os_id: None,
        os_name: server.nps_os,
        cpu: server.cpu0_model,
        ram: if server.total_ram > 0 {
            server.total_ram.to_string()
        } else {
            String::new()
        },
        metal_id: u32::try_from(server.id).ok(),
    })
}

fn fallback(value: &str, empty: &str) -> String {
    if value.is_empty() {
        empty.to_string()
    } else {
        value.to_string()
    }
}

async fn load_server_panes(
    client: Arc<NaClient>, mbpkgid: u32, metal_id: Option<u32>,
    is_virtual: bool,
) -> Result<PaneData, String> {
    let status = if is_virtual {
        SrvStatus::get(&client, mbpkgid)
            .await
            .ok()
            .map(|status| status.status)
    } else {
        None
    };
    let _ = metal_id;
    let (jobs, v4, v6, bandwidth) = tokio::join!(
        SrvJob::list(&client, mbpkgid),
        IPv4::list(&client, mbpkgid),
        IPv6::list(&client, mbpkgid),
        MonthlyBw::list(&client, mbpkgid),
    );
    let jobs = jobs
        .map(|rows| {
            rows.iter()
                .map(|job| {
                    vec![
                        job.id.to_string(),
                        job.ts_insert.to_string(),
                        job.status.to_string(),
                        job.command.clone(),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    let mut addresses = Vec::new();
    if let Ok(rows) = v4 {
        addresses.extend(rows.iter().map(|row| {
            address_line(
                "ipv4",
                &row.ip,
                &row.netmask,
                &row.gateway,
                &row.reverse,
            )
        }));
    }
    if let Ok(rows) = v6 {
        addresses.extend(rows.iter().map(|row| {
            address_line(
                "ipv6",
                &row.ip,
                &row.netmask,
                &row.gateway,
                &row.reverse,
            )
        }));
    }
    let mut bandwidth = bandwidth.unwrap_or_default();
    bandwidth.sort_by(|left, right| left.date.cmp(&right.date));
    let bandwidth = bandwidth
        .iter()
        .map(|row| {
            vec![row.date.clone(), row.rx.to_string(), row.tx.to_string()]
        })
        .collect();
    Ok(PaneData {
        mbpkgid,
        status,
        jobs,
        addresses,
        bandwidth,
    })
}

fn address_line(
    kind: &str, ip: &str, netmask: &str, gateway: &str, reverse: &str,
) -> Vec<String> {
    vec![
        kind.to_string(),
        ip.to_string(),
        netmask.to_string(),
        gateway.to_string(),
        reverse.to_string(),
    ]
}

async fn load_keys(client: Arc<NaClient>) -> Result<Vec<KeyRow>, String> {
    let mut rows = SSHKeys::list(&client)
        .await
        .map_err(|err| err.to_string())?
        .into_iter()
        .map(|key| KeyRow {
            id: key.id,
            name: key.name,
            fingerprint: key.fingerprint,
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| row.id);
    Ok(rows)
}

async fn load_locations(client: Arc<NaClient>) -> Result<Vec<LocRow>, String> {
    let mut rows = Location::list(&client)
        .await
        .map_err(|err| err.to_string())?
        .into_iter()
        .map(|row| LocRow {
            id: row.id,
            name: row.name,
            continent: row.continent,
            iata: row.iata_code,
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| row.id);
    Ok(rows)
}

async fn load_location(
    client: Arc<NaClient>, id: u32,
) -> Result<Detail, String> {
    let (location, sizes) =
        tokio::join!(Location::get(&client, id), Sizes::list(&client, id));
    let location = location.map_err(|err| err.to_string())?;
    let mut fields = vec![
        ("id".into(), location.id.to_string()),
        ("name".into(), location.name.clone()),
        ("iata".into(), location.iata_code),
        ("continent".into(), location.continent),
        ("disabled".into(), location.disabled.to_string()),
    ];
    if !location.latitude.is_empty() || !location.longitude.is_empty() {
        fields.push((
            "coordinates".into(),
            format!("{}, {}", location.latitude, location.longitude),
        ));
    }
    let mut sections = Vec::new();
    if !location.status.is_empty() {
        sections.push((
            "status".into(),
            location
                .status
                .into_iter()
                .take(8)
                .map(|status| {
                    format!(
                        "{}  {}",
                        status.status_name, status.container_status
                    )
                })
                .collect(),
        ));
    }
    sections.push(match sizes {
        Ok(rows) => (
            "sizes".into(),
            rows.into_iter()
                .take(8)
                .map(|size| {
                    format!(
                        "{}  ram {}  disk {}",
                        size.plan, size.ram, size.disk
                    )
                })
                .collect(),
        ),
        Err(err) => ("sizes".into(), vec![err.to_string()]),
    });
    Ok(Detail {
        title: location.name,
        subtitle: format!("location {}", location.id),
        fields,
        sections,
    })
}

async fn load_zones(client: Arc<NaClient>) -> Result<Vec<ZoneListRow>, String> {
    let mut rows = Zone::list(&client)
        .await
        .map_err(|err| err.to_string())?
        .into_iter()
        .map(|zone| ZoneListRow {
            id: zone.id,
            name: zone.name,
            zone_type: zone.zone_type,
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| row.id);
    Ok(rows)
}

async fn load_zone(client: Arc<NaClient>, id: u32) -> Result<Detail, String> {
    let zone = Zone::get(&client, id)
        .await
        .map_err(|err| err.to_string())?;
    let mut fields = vec![
        ("id".into(), zone.id.to_string()),
        ("name".into(), zone.name.clone()),
        ("type".into(), zone.zone_type),
    ];
    if let Some(ttl) = zone.ttl {
        fields.push(("ttl".into(), ttl_text(&ttl)));
    }
    if let Some(soa) = zone.soa.as_ref() {
        fields.push(("soa".into(), soa.primary.clone()));
        fields.push(("hostmaster".into(), soa.hostmaster.clone()));
        fields.push(("serial".into(), soa.serial.clone()));
    }
    let mut sections = Vec::new();
    if let Some(records) = zone.records.as_ref().filter(|rows| !rows.is_empty())
    {
        sections.push(("records".into(), record_lines(records)));
    }
    if let Some(ns) = zone.ns.as_ref().filter(|rows| !rows.is_empty()) {
        sections.push(("ns".into(), record_lines(ns)));
    }
    Ok(Detail {
        title: zone.name,
        subtitle: format!("zone {}", zone.id),
        fields,
        sections,
    })
}

fn record_lines(records: &[rnaapi::endpoints::Record]) -> Vec<String> {
    records
        .iter()
        .take(12)
        .map(|record| {
            format!(
                "{}  {}  {}  {}",
                record.id, record.name, record.record_type, record.content
            )
        })
        .collect()
}

fn ttl_text(ttl: &rnaapi::endpoints::TtlType) -> String {
    match ttl {
        rnaapi::endpoints::TtlType::StringKey(value) => value.clone(),
        rnaapi::endpoints::TtlType::IntegerKey(value) => value.to_string(),
    }
}

async fn load_account(client: Arc<NaClient>) -> Result<Detail, String> {
    let (details, invoices, images) = tokio::join!(
        Details::get(&client),
        Invoices::list(&client),
        Image::list(&client),
    );
    let details = details.map_err(|err| err.to_string())?;
    let title = if details.fullname.is_empty() {
        "Account".to_string()
    } else {
        details.fullname.clone()
    };
    let fields = vec![
        ("name".into(), details.fullname),
        ("email".into(), details.email),
        ("company".into(), details.companyname),
        ("address".into(), details.address1),
        ("city".into(), details.city),
        ("state".into(), details.state),
        ("postcode".into(), details.postcode),
        ("country".into(), details.country),
        ("phone".into(), details.phonenumber),
        ("status".into(), details.status),
    ];
    let sections = vec![
        match invoices {
            Ok(rows) => (
                "invoices".into(),
                rows.into_iter()
                    .take(8)
                    .map(|invoice| {
                        format!("{}  {}", invoice.id, invoice.status)
                    })
                    .collect(),
            ),
            Err(err) => ("invoices".into(), vec![err.to_string()]),
        },
        match images {
            Ok(rows) => (
                "images".into(),
                rows.into_iter()
                    .take(8)
                    .map(|image| {
                        format!(
                            "{}  {}",
                            image.id,
                            image.os.unwrap_or_else(|| "image".to_string())
                        )
                    })
                    .collect(),
            ),
            Err(err) => ("images".into(), vec![err.to_string()]),
        },
    ];
    Ok(Detail {
        title,
        subtitle: "account".into(),
        fields,
        sections,
    })
}

fn appearance(_state: &App, theme: &Theme) -> iced::application::Appearance {
    let palette = theme.extended_palette();
    iced::application::Appearance {
        background_color: palette.background.base.color,
        text_color: palette.background.base.text,
    }
}

fn scheme_stream() -> impl Stream<Item = Message> {
    iced::stream::channel(16, |mut output| async move {
        let (tx, rx) = std::sync::mpsc::channel();
        // A parked `spawn_blocking` recv never finishes, and dropping the
        // tokio runtime waits for that blocking thread. The desktop process
        // then stays up after the window is gone. Poll instead, and join the
        // watcher when this subscription is dropped.
        let _watch = ThemeWatch::spawn(tx);
        loop {
            match rx.try_recv() {
                Ok(theme) => {
                    if output.send(Message::Scheme(theme)).await.is_err() {
                        break;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(std::time::Duration::from_millis(50))
                        .await;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            }
        }
    })
}

/// Stops the theme thread. `stop` wakes a wait so shutdown does not sit
/// through the poll interval, and `Drop` joins the thread.
struct ThemeWatch {
    stop: Arc<ThemeStop>,
    handle: Option<std::thread::JoinHandle<()>>,
}

struct ThemeStop {
    flag: AtomicBool,
    lock: Mutex<()>,
    wake: Condvar,
}

impl ThemeStop {
    fn new() -> Self {
        Self {
            flag: AtomicBool::new(false),
            lock: Mutex::new(()),
            wake: Condvar::new(),
        }
    }

    fn stopped(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    fn stop(&self) {
        let _guard = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        self.flag.store(true, Ordering::SeqCst);
        self.wake.notify_all();
    }

    fn wait_ms(&self, millis: u64) {
        let guard = self.lock.lock().unwrap_or_else(|err| err.into_inner());
        if self.stopped() {
            return;
        }
        let _ = self
            .wake
            .wait_timeout(guard, std::time::Duration::from_millis(millis));
    }
}

impl ThemeWatch {
    fn spawn(tx: std::sync::mpsc::Sender<Theme>) -> Self {
        let stop = Arc::new(ThemeStop::new());
        let flag = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("rnadesk-theme".to_string())
            .spawn(move || watch_theme(tx, flag))
            .ok();
        Self { stop, handle }
    }
}

impl Drop for ThemeWatch {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn watch_theme(tx: std::sync::mpsc::Sender<Theme>, stop: Arc<ThemeStop>) {
    if tx.send(system_theme()).is_err() || stop.stopped() {
        return;
    }
    match dark_light::subscribe() {
        Ok(watcher) => {
            while !stop.stopped() {
                match watcher.try_recv() {
                    Ok(_) => {
                        if tx.send(system_theme()).is_err() {
                            return;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        stop.wait_ms(100)
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                }
            }
        }
        Err(_) => {
            let mut last = system_theme();
            while !stop.stopped() {
                stop.wait_ms(2_000);
                if stop.stopped() {
                    break;
                }
                let next = system_theme();
                if next != last {
                    last = next.clone();
                    if tx.send(next).is_err() {
                        break;
                    }
                }
            }
        }
    }
}

fn header_bar(selected: TabId) -> Element<'static, Message> {
    let tabs = row(TabId::ALL.map(|tab| {
        segment(tab.label(), tab == selected, Message::Tab(tab), false)
    }))
    .spacing(1);
    let configure = button(text("Configure").size(14))
        .padding([6.0, 14.0])
        .on_press(Message::Configure)
        .style(|theme, status| segment_style(theme, status, false));
    container(
        row![
            text("rnadesk").size(16).font(emphasis()),
            tabs,
            horizontal_space(),
            configure
        ]
        .spacing(18)
        .align_y(alignment::Vertical::Center)
        .width(Length::Fill),
    )
    .padding([10, 16])
    .width(Length::Fill)
    .style(bar_style)
    .into()
}

fn status_bar(status: String, error: bool) -> Element<'static, Message> {
    let line = text(status)
        .size(13)
        .style(if error { alarm } else { hint });
    container(line)
        .padding([7, 16])
        .width(Length::Fill)
        .style(bar_style)
        .into()
}

fn segment(
    label: &'static str, selected: bool, on_press: Message, compact: bool,
) -> Element<'static, Message> {
    let padding = if compact { [4.0, 12.0] } else { [6.0, 14.0] };
    button(text(label).size(if compact { 13 } else { 14 }))
        .padding(padding)
        .on_press(on_press)
        .style(move |theme, status| segment_style(theme, status, selected))
        .into()
}

fn command_button(label: &'static str) -> Element<'static, Message> {
    button(text(label).size(13))
        .padding([6.0, 12.0])
        .on_press(Message::Command(label))
        .style(toolbar_style)
        .into()
}

fn emphasis() -> Font {
    Font {
        weight: Weight::Semibold,
        ..Font::DEFAULT
    }
}

/// Proportional interface face for the detail pane. Ubuntu 26.04 draws
/// desktop text in Ubuntu Sans. Property rows use this, not a monospace face.
fn detail_font() -> Font {
    Font {
        family: Family::Name("Ubuntu Sans"),
        ..Font::DEFAULT
    }
}

fn detail_emphasis() -> Font {
    Font {
        weight: Weight::Semibold,
        ..detail_font()
    }
}

fn detail_label(content: impl AsRef<str>) -> iced::widget::Text<'static> {
    text(content.as_ref().to_string())
        .font(detail_font())
        .size(13)
        .line_height(1.35)
        .shaping(iced::advanced::text::Shaping::Advanced)
}

fn detail_value(content: impl AsRef<str>) -> iced::widget::Text<'static> {
    text(content.as_ref().to_string())
        .font(detail_font())
        .size(14)
        .line_height(1.45)
        .shaping(iced::advanced::text::Shaping::Advanced)
}

fn title_block(title: &str, subtitle: &str) -> Element<'static, Message> {
    let mut block = column![
        text(title.to_string())
            .size(22)
            .line_height(1.2)
            .font(detail_emphasis())
            .shaping(iced::advanced::text::Shaping::Advanced)
    ]
    .spacing(6)
    .padding(iced::Padding {
        top: 0.0,
        right: 0.0,
        bottom: 10.0,
        left: 0.0,
    });
    if !subtitle.is_empty() {
        block = block.push(detail_label(subtitle).style(hint));
    }
    block.into()
}

fn placeholder(label: &'static str) -> Element<'static, Message> {
    container(text(label).size(14).style(hint))
        .padding([12, 12])
        .into()
}

fn heading(cells: &[(&str, Length)]) -> Element<'static, Message> {
    row(cells.iter().map(|(label, width)| {
        text((*label).to_string())
            .size(12)
            .width(*width)
            .style(hint)
            .into()
    }))
    .spacing(10)
    .padding([8.0, 12.0])
    .align_y(alignment::Vertical::Center)
    .into()
}

fn side_list<'a>(
    cells: &[(&str, Length)], list: iced::widget::Column<'a, Message>,
) -> Element<'a, Message> {
    container(
        column![
            heading(cells),
            scrollable(list.width(Length::Fill))
                .width(Length::Fill)
                .height(Length::Fill)
                .direction(iced::widget::scrollable::Direction::Vertical(
                    iced::widget::scrollable::Scrollbar::new()
                        .width(10)
                        .scroller_width(10),
                )),
        ]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(sidebar_style)
    .into()
}

fn record(
    parts: Vec<(String, Length)>, selected: bool, on_press: Message,
) -> Element<'static, Message> {
    button(
        row(parts
            .into_iter()
            .map(|(value, width)| text(value).size(13).width(width).into()))
        .spacing(10)
        .align_y(alignment::Vertical::Center),
    )
    .width(Length::Fill)
    .padding([8, 12])
    .on_press(on_press)
    .style(move |theme, status| row_style(theme, status, selected))
    .into()
}

fn pane_switch(app: &App) -> Element<'_, Message> {
    let switcher = row(PaneId::ALL.map(|pane| {
        segment(pane.label(), app.pane == pane, Message::Pane(pane), true)
    }))
    .spacing(1);
    let (headers, lines): (&[&str], &[Vec<String>]) = match app.pane {
        PaneId::Jobs => (
            &["id", "inserted", "status", "command"],
            app.jobs.as_slice(),
        ),
        PaneId::Address => (
            &["kind", "ip", "netmask", "gateway", "reverse"],
            app.addresses.as_slice(),
        ),
        PaneId::Bandwidth => (&["date", "rx", "tx"], app.bandwidth.as_slice()),
    };
    let header = row(headers.iter().map(|label| {
        detail_label(*label)
            .size(12)
            .width(Length::Fill)
            .style(hint)
            .into()
    }))
    .spacing(20)
    .padding([4.0, 0.0]);
    let mut body = column![header].spacing(2);
    if lines.is_empty() {
        body = body.push(detail_value("none").style(hint));
    }
    for line in lines {
        body = body.push(
            row(line.iter().map(|cell| {
                detail_value(cell.clone()).width(Length::Fill).into()
            }))
            .spacing(20)
            .padding([6.0, 0.0])
            .align_y(alignment::Vertical::Center),
        );
    }
    column![switcher, body].spacing(18).into()
}

fn value_row(line: &str) -> Element<'static, Message> {
    let cells: Vec<&str> =
        line.split("  ").filter(|cell| !cell.is_empty()).collect();
    if cells.len() < 2 {
        return detail_value(line).into();
    }
    row(cells
        .into_iter()
        .map(|cell| detail_value(cell).width(Length::Fill).into()))
    .spacing(20)
    .padding([6.0, 0.0])
    .align_y(alignment::Vertical::Center)
    .into()
}

fn hint(theme: &Theme) -> iced::widget::text::Style {
    let palette = theme.extended_palette();
    iced::widget::text::Style {
        color: Some(palette.background.base.text.scale_alpha(0.68)),
    }
}

fn alarm(theme: &Theme) -> iced::widget::text::Style {
    let palette = theme.extended_palette();
    iced::widget::text::Style {
        color: Some(palette.danger.base.color),
    }
}

fn ok_ink(theme: &Theme) -> iced::widget::text::Style {
    let palette = theme.extended_palette();
    iced::widget::text::Style {
        color: Some(palette.success.base.color),
    }
}

fn section_label(theme: &Theme) -> iced::widget::text::Style {
    let palette = theme.extended_palette();
    iced::widget::text::Style {
        color: Some(palette.primary.base.color),
    }
}

fn segment_style(
    theme: &Theme, status: ButtonStatus, selected: bool,
) -> button_style::Style {
    let palette = theme.extended_palette();
    let pair = if selected {
        palette.primary.strong
    } else {
        match status {
            ButtonStatus::Hovered | ButtonStatus::Pressed => {
                palette.background.strong
            }
            ButtonStatus::Active | ButtonStatus::Disabled => {
                palette.background.base
            }
        }
    };
    button_style::Style {
        background: Some(Background::Color(pair.color)),
        text_color: pair.text,
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..button_style::Style::default()
    }
}

fn toolbar_style(theme: &Theme, status: ButtonStatus) -> button_style::Style {
    let palette = theme.extended_palette();
    let pair = match status {
        ButtonStatus::Hovered | ButtonStatus::Pressed => {
            palette.secondary.strong
        }
        ButtonStatus::Active | ButtonStatus::Disabled => palette.secondary.base,
    };
    button_style::Style {
        background: Some(Background::Color(pair.color)),
        text_color: pair.text,
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..button_style::Style::default()
    }
}

fn row_style(
    theme: &Theme, status: ButtonStatus, selected: bool,
) -> button_style::Style {
    let palette = theme.extended_palette();
    if selected {
        return button_style::Style {
            background: Some(Background::Color(palette.primary.weak.color)),
            text_color: palette.primary.weak.text,
            border: border::rounded(0),
            ..button_style::Style::default()
        };
    }
    let (background, text_color) = match status {
        ButtonStatus::Hovered | ButtonStatus::Pressed => (
            Some(Background::Color(palette.background.strong.color)),
            palette.background.strong.text,
        ),
        ButtonStatus::Active | ButtonStatus::Disabled => {
            (None, palette.background.weak.text)
        }
    };
    button_style::Style {
        background,
        text_color,
        border: border::rounded(0),
        ..button_style::Style::default()
    }
}

fn desk_panes(ratio: f32) -> pane_grid::State<Side> {
    pane_grid::State::with_configuration(pane_grid::Configuration::Split {
        axis: pane_grid::Axis::Vertical,
        ratio,
        a: Box::new(pane_grid::Configuration::Pane(Side::List)),
        b: Box::new(pane_grid::Configuration::Pane(Side::Detail)),
    })
}

fn apply_pane_resize(
    panes: &mut pane_grid::State<Side>, split: pane_grid::Split, ratio: f32,
) {
    panes.resize(split, ratio.clamp(0.18, 0.82));
}

fn restore_navigation(
    tab: &mut TabId, pane: &mut PaneId, server: &mut Option<usize>,
    key: &mut Option<usize>, location: &mut Option<usize>,
    zone: &mut Option<usize>, banner: &mut String, banner_error: &mut bool,
    panes: &mut pane_grid::State<Side>, place: &Place,
) {
    *tab = place.tab;
    *pane = place.pane;
    *server = place.server;
    *key = place.key;
    *location = place.location;
    *zone = place.zone;
    *banner = place.banner.clone();
    *banner_error = place.banner_error;
    let split = match panes.layout() {
        pane_grid::Node::Split { id, .. } => Some(*id),
        pane_grid::Node::Pane(_) => None,
    };
    if let Some(split) = split {
        apply_pane_resize(panes, split, place.split);
    }
}

/// Side-by-side panes. `PaneGrid` keeps the pointer resize going after the
/// cursor leaves the divider, and `apply_pane_resize` stores the ratio.
fn split_panes<'a>(
    panes: &'a pane_grid::State<Side>, list: Element<'a, Message>,
    detail: Element<'a, Message>,
) -> Element<'a, Message> {
    let slots = std::cell::RefCell::new((Some(list), Some(detail)));
    let grid = pane_grid::PaneGrid::new(panes, |_pane, side, _maximized| {
        let mut slots = slots.borrow_mut();
        let body = match side {
            Side::List => slots.0.take(),
            Side::Detail => slots.1.take(),
        }
        .unwrap_or_else(|| placeholder("none"));
        let body: Element<'_, Message> = match side {
            Side::List => body,
            Side::Detail => detail_frame(body).into(),
        };
        let style = match side {
            Side::List => sidebar_style,
            Side::Detail => canvas_style,
        };
        pane_grid::Content::new(body).style(style)
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .spacing(8)
    .on_resize(10, Message::PaneResized);
    container(grid)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(bar_style)
        .into()
}

fn pane_scroll<'a>(
    content: Element<'a, Message>,
) -> container::Container<'a, Message> {
    detail_frame(content)
}

fn detail_frame<'a>(
    content: Element<'a, Message>,
) -> container::Container<'a, Message> {
    container(
        scrollable(
            container(content)
                .padding(iced::Padding {
                    top: 22.0,
                    right: 20.0,
                    bottom: 28.0,
                    left: 36.0,
                })
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(iced::widget::scrollable::Direction::Vertical(
            iced::widget::scrollable::Scrollbar::new()
                .width(10)
                .scroller_width(10),
        )),
    )
    .width(Length::Fill)
    .height(Length::Fill)
}

fn window_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.base.color.into()),
        text_color: Some(palette.background.base.text),
        ..container::Style::default()
    }
}

fn bar_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.weak.color.into()),
        text_color: Some(palette.background.weak.text),
        ..container::Style::default()
    }
}

fn sidebar_style(theme: &Theme) -> container::Style {
    bar_style(theme)
}

fn canvas_style(theme: &Theme) -> container::Style {
    window_style(theme)
}

/// Light or dark from the desktop preference.
///
/// On Linux, `prefer-dark` and `prefer-light` from
/// `gsettings get org.gnome.desktop.interface color-scheme` win. `default`
/// follows `dark_light::detect`, which reads the XDG portal key
/// `org.freedesktop.appearance` `color-scheme` (`1` dark, `2` light, `0` no
/// preference). On macOS that call reads `AppleInterfaceStyle`. On Windows
/// it reads `AppsUseLightTheme`. Portal value `0` is no preference, which
/// libadwaita and `prefers-color-scheme` treat as light.
fn system_theme() -> Theme {
    #[cfg(target_os = "linux")]
    if let Some(mode) = gnome_color_scheme() {
        return theme_for(mode);
    }
    theme_for(dark_light::detect().unwrap_or(dark_light::Mode::Unspecified))
}

fn theme_for(mode: dark_light::Mode) -> Theme {
    match mode {
        dark_light::Mode::Dark => Theme::Dark,
        dark_light::Mode::Light | dark_light::Mode::Unspecified => Theme::Light,
    }
}

/// Explicit libadwaita / GNOME color scheme. `default` returns `None` so the
/// caller follows the portal.
#[cfg(target_os = "linux")]
fn gnome_color_scheme() -> Option<dark_light::Mode> {
    match gsettings("org.gnome.desktop.interface", "color-scheme").as_deref() {
        Some("prefer-dark") => Some(dark_light::Mode::Dark),
        Some("prefer-light") => Some(dark_light::Mode::Light),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn gsettings(schema: &str, key: &str) -> Option<String> {
    let output = std::process::Command::new("gsettings")
        .args(["get", schema, key])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    Some(text.trim().trim_matches('\'').to_string())
}

/// How often the open list is fetched again. A created or deleted VM shows
/// up on the next pass, within about 30 seconds. The first tick waits, so
/// boot's own load is not repeated immediately.
const LIST_REFRESH: std::time::Duration = std::time::Duration::from_secs(10);

fn escape_event(
    event: event::Event, _status: event::Status, window: window::Id,
) -> Option<Message> {
    match event {
        event::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            ..
        }) => Some(Message::DismissPopup(window)),
        _ => None,
    }
}

/// Tab and Shift+Tab walk the fields of the popup that received the key.
/// Escape is left for `escape_event`. Ctrl, Alt, and Super are left alone.
fn tab_event(
    event: event::Event, _status: event::Status, window: window::Id,
) -> Option<Message> {
    let event::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        text,
        ..
    }) = event
    else {
        return None;
    };
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return None;
    }
    if is_tab_key(&key, physical_key, text.as_deref()) {
        return Some(Message::CycleFields {
            window,
            forward: !modifiers.shift(),
        });
    }
    let space = matches!(
        key.as_ref(),
        iced::keyboard::Key::Named(iced::keyboard::key::Named::Space)
            | iced::keyboard::Key::Character(" ")
    );
    let enter = matches!(
        key.as_ref(),
        iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter)
    );
    if space || enter {
        return Some(Message::FormActivate {
            window,
            open_menu: space,
        });
    }
    None
}

/// Tab, including platforms that report it as a character or only as a
/// physical key. Shift+Tab is the same key with the shift modifier.
fn is_tab_key(
    key: &iced::keyboard::Key, physical: iced::keyboard::key::Physical,
    text: Option<&str>,
) -> bool {
    physical == iced::keyboard::key::Code::Tab
        || matches!(
            key.as_ref(),
            iced::keyboard::Key::Named(iced::keyboard::key::Named::Tab)
        )
        || matches!(key.as_ref(), iced::keyboard::Key::Character("\t"))
        || text == Some("\t")
}

fn window_sized_event(
    event: event::Event, _status: event::Status, window: window::Id,
) -> Option<Message> {
    match event {
        event::Event::Window(window::Event::Resized(size)) => {
            Some(Message::WindowSized(window, size))
        }
        event::Event::Window(window::Event::Opened { size, .. }) => {
            Some(Message::WindowSized(window, size))
        }
        _ => None,
    }
}

fn window_mapped_event(
    event: event::Event, _status: event::Status, window: window::Id,
) -> Option<Message> {
    match event {
        // iced shows the window, then emits Opened. That is the map.
        event::Event::Window(window::Event::Opened { .. }) => {
            Some(Message::WindowMapped(window))
        }
        _ => None,
    }
}

/// `iced_winit` on Linux calls winit `with_name(application_id, application_id)`.
/// The general name is the X11 `WM_CLASS` class and the Wayland app id.
/// `StartupWMClass` in the desktop file is [`startup::DESKTOP_APP_ID`].
fn apply_desktop_id(settings: window::Settings) -> window::Settings {
    #[cfg(target_os = "linux")]
    {
        let mut settings = settings;
        settings.platform_specific.application_id =
            startup::DESKTOP_APP_ID.to_string();
        settings
    }
    #[cfg(not(target_os = "linux"))]
    {
        settings
    }
}

fn main_window() -> window::Settings {
    apply_desktop_id(window::Settings {
        size: iced::Size::new(1120.0, 720.0),
        position: window::Position::Centered,
        min_size: Some(iced::Size::new(720.0, 480.0)),
        // False so the X button reaches `CloseRequested`. That handler
        // returns `iced::exit()` for this window. A true value would close
        // the window inside iced and leave the daemon running.
        exit_on_close_request: false,
        ..window::Settings::default()
    })
}

/// API key, then the three save destinations, in the order they are drawn.
const CONFIGURE_FIELDS: usize = 4;

/// Old floor. A short key used to stay this wide. The fixed window is wider.
const CONFIGURE_MIN_WIDTH: f32 = 720.0;

/// Glyphs of a long API key the field is built to show at 16px, the input size.
const CONFIGURE_KEY_GLYPHS: f32 = 80.0;
const CONFIGURE_FORM_PADDING: f32 = 32.0;
const CONFIGURE_FIELD_PADDING: f32 = 16.0;
/// Room past the last character, same allowance the old grow-to-fit used.
const CONFIGURE_ROOM_PAST_LAST: f32 = 48.0;

/// Fixed Configure size. Typing does not change it. Dragging can make it larger.
///
/// Width is one 16px unit per glyph of a long key, plus the form padding, the
/// field padding, and room past the last character. Height fits the key field,
/// the three save choices, and the buttons.
const CONFIGURE_WIDTH: f32 = CONFIGURE_KEY_GLYPHS * 16.0
    + CONFIGURE_FORM_PADDING
    + CONFIGURE_FIELD_PADDING
    + CONFIGURE_ROOM_PAST_LAST;
const CONFIGURE_HEIGHT: f32 = 520.0;

fn configure_window() -> window::Settings {
    let size = iced::Size::new(
        CONFIGURE_WIDTH.max(CONFIGURE_MIN_WIDTH),
        CONFIGURE_HEIGHT,
    );
    apply_desktop_id(window::Settings {
        size,
        position: window::Position::Centered,
        // The floor is the fixed size, so a drag can only make the window larger.
        min_size: Some(size),
        resizable: true,
        // A required prompt stays up. Optional Configure closes from Cancel.
        exit_on_close_request: false,
        ..window::Settings::default()
    })
}

fn configure_input_id() -> iced::widget::text_input::Id {
    iced::widget::text_input::Id::new("configure-api-key")
}

fn spawn_configure(
    draft: String, destination: Option<credential::Store>, required: bool,
) -> (ConfigureWindow, Task<Message>) {
    let (id, open) = window::open(configure_window());
    let window = ConfigureWindow {
        id,
        draft,
        destination,
        error: String::new(),
        required,
        focus: 0,
    };
    // Focus runs from PopupOpened, after this window's widgets exist.
    // Focusing here races the open and the operation finds nothing.
    (window, open.map(Message::PopupOpened))
}

fn configure_view(configure: &ConfigureWindow) -> Element<'_, Message> {
    let mut form = column![
        text("Configure").size(18).font(emphasis()),
        text(format!(
            "Enter the API key. rnacli and rnatui read this value from the {} environment variable.",
            credential::ENV_VAR
        ))
        .size(13)
        .style(hint)
        .width(Length::Fill),
    ]
    .spacing(8)
    .width(Length::Fill);
    if configure.required {
        form = form.push(
            text(
                "This window stays open until you enter that API key and choose where to save it.",
            )
            .size(13)
            .style(hint)
            .width(Length::Fill),
        );
    }
    form = form
        .push(text(credential::ENV_VAR).size(13).style(hint))
        .push(field_anchor(
            configure.id,
            0,
            text_input("API key", &configure.draft)
                .id(configure_input_id())
                .on_input(|value| Message::ConfigureDraft(DraftKey(value)))
                .on_submit(Message::ConfigureSave)
                .padding(8)
                .size(16)
                .width(Length::Fill),
        ))
        .push(text("Save the API key to").size(13).style(hint))
        .push(configure_choice(
            configure,
            1,
            "Shell startup files this account uses, so rnacli and rnatui see it",
            credential::Store::Shell,
        ))
        .push(configure_choice(
            configure,
            2,
            "Config file ~/.config/rnadesk/conf.yaml",
            credential::Store::File,
        ))
        .push(configure_choice(
            configure,
            3,
            "Login keyring, unlocked at login, not written in a file",
            credential::Store::Keyring,
        ));
    if !configure.error.is_empty() {
        form = form.push(text(configure.error.clone()).size(13).style(alarm));
    }
    let mut buttons = row![
        button(text("Save").size(13))
            .padding([6.0, 12.0])
            .on_press(Message::ConfigureSave)
            .style(button_style::primary),
    ]
    .spacing(8);
    if !configure.required {
        buttons = buttons.push(
            button(text("Cancel").size(13))
                .padding([6.0, 12.0])
                .on_press(Message::DismissPopup(configure.id))
                .style(button_style::secondary),
        );
    }
    form = form.push(buttons);
    container(
        scrollable(container(form).padding(16).width(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .direction(iced::widget::scrollable::Direction::Vertical(
                iced::widget::scrollable::Scrollbar::new()
                    .width(10)
                    .scroller_width(10),
            )),
    )
    .id(form_container_id(configure.id))
    .width(Length::Fill)
    .height(Length::Fill)
    .style(window_style)
    .into()
}

fn popup_window(fields: usize) -> window::Settings {
    let height = (200.0 + fields as f32 * 72.0).clamp(220.0, 680.0);
    apply_desktop_id(window::Settings {
        size: iced::Size::new(560.0, height),
        position: window::Position::Centered,
        min_size: Some(iced::Size::new(420.0, 200.0)),
        resizable: true,
        // True closes only this popup. `WindowClosed` then restores the
        // main view. It does not exit the process.
        exit_on_close_request: true,
        ..window::Settings::default()
    })
}

/// Configure window. `draft` is the credential being edited.
#[derive(Clone)]
struct ConfigureWindow {
    id: window::Id,
    draft: String,
    destination: Option<credential::Store>,
    error: String,
    /// First launch, or a later launch that still has no key.
    required: bool,
    /// 0 is the API key. 1, 2, and 3 are the save destinations.
    focus: usize,
}

/// Main-window navigation captured when a popup opens.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    tab: TabId,
    pane: PaneId,
    server: Option<usize>,
    key: Option<usize>,
    location: Option<usize>,
    zone: Option<usize>,
    split: f32,
    banner: String,
    banner_error: bool,
}

#[derive(Clone, Debug)]
struct DeskPrompt {
    title: String,
    submit: &'static str,
    fields: Vec<PromptField>,
    error: String,
    action: DeskAction,
    /// Index into `fields`. Tab and Shift+Tab move this.
    focus: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    label: String,
    value: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.label)
    }
}

#[derive(Clone, Debug)]
enum FieldKind {
    Text,
    /// `value` is what the API receives. Typing filters the menu.
    /// `free_text` also keeps the typed string, for record types rnatui
    /// lets the operator enter beyond the named set.
    Menu {
        options: Vec<Choice>,
        picked: Option<usize>,
        free_text: bool,
        open: bool,
        query: String,
        /// False until a catalog response fills plan, location, image, or ssh key.
        loaded: bool,
    },
}

#[derive(Clone, Debug)]
struct PromptField {
    label: String,
    value: String,
    kind: FieldKind,
}

#[derive(Clone, Debug)]
struct Catalog {
    plans: Vec<Choice>,
    images: Vec<Choice>,
    locations: Vec<Choice>,
    keys: Vec<Choice>,
    errors: Vec<String>,
}

#[derive(Clone, Debug)]
enum DeskAction {
    Power {
        verb: &'static str,
        mbpkgid: u32,
        is_virtual: bool,
    },
    CreateServer,
    Rebuild {
        mbpkgid: u32,
        fqdn: String,
    },
    DeleteServer {
        mbpkgid: u32,
        fqdn: String,
    },
    CancelServer {
        mbpkgid: u32,
        fqdn: String,
    },
    NewKey,
    UpdateKey {
        id: u32,
    },
    DeleteKey {
        id: u32,
        name: String,
    },
    CreateZone,
    DeleteZone {
        id: u32,
        name: String,
    },
    CreateRecord {
        domain_id: i64,
        zone: String,
    },
    UpdateRecord {
        domain_id: i64,
        zone: String,
    },
    DeleteRecord {
        zone: String,
    },
    ConfirmDeleteRecord {
        id: u32,
        name: String,
        zone: String,
    },
}

fn prompt_field(label: &str, value: &str) -> PromptField {
    PromptField {
        label: label.to_string(),
        value: value.to_string(),
        kind: FieldKind::Text,
    }
}

fn menu_field(
    label: &str, options: Vec<Choice>, free_text: bool,
) -> PromptField {
    menu_field_at(label, options, free_text, true)
}

fn catalog_menu(label: &str) -> PromptField {
    menu_field_at(label, Vec::new(), false, false)
}

fn menu_field_at(
    label: &str, options: Vec<Choice>, free_text: bool, loaded: bool,
) -> PromptField {
    PromptField {
        label: label.to_string(),
        value: String::new(),
        kind: FieldKind::Menu {
            options,
            picked: None,
            free_text,
            open: false,
            query: String::new(),
            loaded,
        },
    }
}

fn build_server_prompt(
    title: impl Into<String>, submit: &'static str, action: DeskAction,
) -> DeskPrompt {
    DeskPrompt {
        title: title.into(),
        submit,
        fields: vec![
            prompt_field("fqdn", ""),
            catalog_menu("plan"),
            catalog_menu("location"),
            catalog_menu("image"),
            catalog_menu("ssh key"),
        ],
        error: String::new(),
        action,
        focus: 0,
    }
}

fn record_type_menu() -> PromptField {
    menu_field(
        "type",
        ["A", "AAAA", "CNAME", "MX", "TXT"]
            .into_iter()
            .map(|value| Choice {
                label: value.to_string(),
                value: value.to_string(),
            })
            .collect(),
        true,
    )
}

fn record_prompt(
    title: impl Into<String>, submit: &'static str, with_id: bool,
    action: DeskAction,
) -> DeskPrompt {
    let mut fields = Vec::new();
    if with_id {
        fields.push(prompt_field("id", ""));
    }
    fields.extend([
        prompt_field("name", ""),
        record_type_menu(),
        prompt_field("content", ""),
        prompt_field("ttl", ""),
        prompt_field("prio", ""),
    ]);
    DeskPrompt {
        title: title.into(),
        submit,
        fields,
        error: String::new(),
        action,
        focus: 0,
    }
}

fn build_prompt(
    title: impl Into<String>, submit: &'static str, labels: &[&str],
    action: DeskAction,
) -> DeskPrompt {
    DeskPrompt {
        title: title.into(),
        submit,
        fields: labels.iter().map(|label| prompt_field(label, "")).collect(),
        error: String::new(),
        action,
        focus: 0,
    }
}

fn popup_view(id: window::Id, prompt: &DeskPrompt) -> Element<'_, Message> {
    let mut form =
        column![text(prompt.title.clone()).size(18).font(emphasis())]
            .spacing(8);
    if !prompt.error.is_empty() {
        form = form.push(text(prompt.error.clone()).size(13).style(alarm));
    }
    for (index, field) in prompt.fields.iter().enumerate() {
        form = form.push(text(field.label.clone()).size(13).style(hint));
        if matches!(prompt.action, DeskAction::NewKey)
            && field.label == "public key"
        {
            form = form.push(
                button(text("Choose key file").size(13))
                    .padding([6.0, 12.0])
                    .on_press(Message::PickKey(id))
                    .style(button_style::secondary),
            );
        }
        form = form.push(field_anchor(
            id,
            index,
            field_control(id, index, field, prompt.focus == index),
        ));
    }
    form = form.push(
        row![
            button(text(prompt.submit).size(13))
                .padding([6.0, 12.0])
                .on_press(Message::PromptSubmit(id))
                .style(button_style::primary),
            button(text("Cancel").size(13))
                .padding([6.0, 12.0])
                .on_press(Message::DismissPopup(id))
                .style(button_style::secondary),
        ]
        .spacing(8),
    );
    container(
        scrollable(container(form).padding(16).width(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .direction(iced::widget::scrollable::Direction::Vertical(
                iced::widget::scrollable::Scrollbar::new()
                    .width(10)
                    .scroller_width(10),
            )),
    )
    .id(form_container_id(id))
    .width(Length::Fill)
    .height(Length::Fill)
    .style(window_style)
    .into()
}

fn field_control(
    id: window::Id, index: usize, field: &PromptField, focused: bool,
) -> Element<'_, Message> {
    let FieldKind::Menu {
        options,
        open,
        query,
        loaded,
        ..
    } = &field.kind
    else {
        return text_input(&field.label, &field.value)
            .id(field_input_id(id, index))
            .on_input(move |value| Message::PromptInput(id, index, value))
            .on_submit(Message::PromptSubmit(id))
            .padding(8)
            .width(Length::Fill)
            .into();
    };
    if !*open {
        let style = if focused {
            choice_button_focused
        } else {
            choice_button
        };
        return button(text(menu_caption(field)).size(13))
            .on_press(Message::ChoiceOpen(id, index))
            .padding(8)
            .width(Length::Fill)
            .style(style)
            .into();
    }
    let rows = menu_rows(id, index, options, query, *loaded);
    let control = text_input("Search", query)
        .id(choice_input_id(id, index))
        .on_input(move |text| Message::ChoiceQuery(id, index, text))
        .on_submit(Message::ChoiceAccept(id, index))
        .padding(8)
        .width(Length::Fill)
        .into();
    DropDown {
        control,
        rows,
        on_close: Message::ChoiceClose(id, index),
    }
    .into()
}

fn choice_input_id(
    id: window::Id, index: usize,
) -> iced::widget::text_input::Id {
    iced::widget::text_input::Id::new(format!("choice-{id}-{index}"))
}

fn field_input_id(
    id: window::Id, index: usize,
) -> iced::widget::text_input::Id {
    iced::widget::text_input::Id::new(format!("field-{id}-{index}"))
}

fn form_container_id(id: window::Id) -> container::Id {
    container::Id::new(format!("form-{id}"))
}

/// Next or previous field. The ends wrap. An empty form stays at 0.
fn next_focus(index: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    let index = index % len;
    if forward {
        (index + 1) % len
    } else if index == 0 {
        len - 1
    } else {
        index - 1
    }
}

/// Focus one text input and unfocus every other one, then paint.
///
/// `text_input::focus` is an effect: it changes widget state and produces
/// nothing, and iced 0.13 does not redraw after a widget operation. The
/// caret stays where it was until some later mouse event. This operation
/// finishes with a value so [`Message::FocusPainted`] can run after the
/// state change and the window is drawn again.
fn focus_input(id: text_input::Id) -> Task<Message> {
    iced::advanced::widget::operate(FocusText {
        target: iced::advanced::widget::Id::from(id),
    })
    .map(|_| Message::FocusPainted)
}

/// Unfocus every text input. Used when Tab lands on a menu or a radio,
/// which are not `text_input` widgets. Also paints, for the same reason
/// as [`focus_input`].
fn blur_inputs() -> Task<Message> {
    iced::advanced::widget::operate(BlurText).map(|_| Message::FocusPainted)
}

struct FocusText {
    target: iced::advanced::widget::Id,
}

impl Operation<()> for FocusText {
    fn container(
        &mut self, _id: Option<&iced::advanced::widget::Id>,
        _bounds: Rectangle,
        operate_on_children: &mut dyn FnMut(&mut dyn Operation<()>),
    ) {
        operate_on_children(self);
    }

    fn focusable(
        &mut self, state: &mut dyn Focusable,
        id: Option<&iced::advanced::widget::Id>,
    ) {
        match id {
            Some(id) if id == &self.target => state.focus(),
            _ => state.unfocus(),
        }
    }

    fn finish(&self) -> Outcome<()> {
        Outcome::Some(())
    }
}

struct BlurText;

impl Operation<()> for BlurText {
    fn container(
        &mut self, _id: Option<&iced::advanced::widget::Id>,
        _bounds: Rectangle,
        operate_on_children: &mut dyn FnMut(&mut dyn Operation<()>),
    ) {
        operate_on_children(self);
    }

    fn focusable(
        &mut self, state: &mut dyn Focusable,
        _id: Option<&iced::advanced::widget::Id>,
    ) {
        state.unfocus();
    }

    fn finish(&self) -> Outcome<()> {
        Outcome::Some(())
    }
}

fn configure_choice<'a>(
    configure: &'a ConfigureWindow, index: usize, label: &'a str,
    store: credential::Store,
) -> Element<'a, Message> {
    let focused = configure.focus == index;
    field_anchor(
        configure.id,
        index,
        container(radio(
            label,
            store,
            configure.destination,
            Message::ConfigureStore,
        ))
        .width(Length::Fill)
        .padding(4)
        .style(move |theme: &Theme| {
            let color = if focused {
                theme.extended_palette().primary.strong.color
            } else {
                iced::Color::TRANSPARENT
            };
            container::Style {
                border: Border {
                    color,
                    width: 2.0,
                    radius: 4.0.into(),
                },
                ..container::Style::default()
            }
        }),
    )
}

/// Index of `id` after a reload. A missing row falls back to the first one
/// so a deleted VM does not leave the selection past the end of the list.
fn resolve_index<T>(
    rows: &[T], id: Option<u32>, id_of: impl Fn(&T) -> u32,
) -> Option<usize> {
    if let Some(id) = id
        && let Some(index) = rows.iter().position(|row| id_of(row) == id)
    {
        return Some(index);
    }
    rows.first().map(|_| 0)
}

fn saved_row_ids(
    places: &HashMap<window::Id, Place>,
    index_of: impl Fn(&Place) -> Option<usize>,
    id_at: impl Fn(usize) -> Option<u32>,
) -> Vec<(window::Id, Option<u32>)> {
    places
        .iter()
        .map(|(window, place)| (*window, index_of(place).and_then(&id_at)))
        .collect()
}

fn write_saved_rows<T>(
    places: &mut HashMap<window::Id, Place>,
    saved: Vec<(window::Id, Option<u32>)>, rows: &[T],
    slot: impl Fn(&mut Place) -> &mut Option<usize>, id_of: impl Fn(&T) -> u32,
) {
    for (window, id) in saved {
        if let Some(place) = places.get_mut(&window) {
            *slot(place) = resolve_index(rows, id, &id_of);
        }
    }
}

fn menu_caption(field: &PromptField) -> String {
    let FieldKind::Menu {
        options,
        picked,
        free_text,
        loaded,
        ..
    } = &field.kind
    else {
        return field.value.clone();
    };
    if let Some(index) = *picked {
        if let Some(choice) = options.get(index) {
            return choice.label.clone();
        }
    }
    if *free_text && !field.value.is_empty() {
        return field.value.clone();
    }
    if !*loaded {
        return "loading".to_string();
    }
    if options.is_empty() {
        return "none".to_string();
    }
    "choose".to_string()
}

fn menu_rows(
    id: window::Id, index: usize, options: &[Choice], query: &str, loaded: bool,
) -> Vec<(String, Option<Message>)> {
    if !loaded {
        return vec![("loading".into(), None)];
    }
    let filtered = filter_choices(options, query);
    if filtered.is_empty() {
        return vec![("none".into(), None)];
    }
    filtered
        .into_iter()
        .map(|choice| {
            (
                choice.label.clone(),
                Some(Message::ChoicePicked(id, index, choice.clone())),
            )
        })
        .collect()
}

fn filter_choices<'a>(options: &'a [Choice], query: &str) -> Vec<&'a Choice> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return options.iter().collect();
    }
    options
        .iter()
        .filter(|choice| {
            choice.label.to_lowercase().contains(&query)
                || choice.value.to_lowercase().contains(&query)
        })
        .collect()
}

/// One menu row, including its padding. The overlay uses this to decide
/// whether the list fits under the field.
const MENU_ROW: f32 = 34.0;
const MENU_MARGIN: f32 = 4.0;

/// Place a menu inside the popup. A list that would pass the bottom opens
/// upward when that side has room, and otherwise uses whichever side is
/// taller. A list that would pass the right edge shifts left.
fn place_menu(
    anchor: Rectangle, window: Size, content_height: f32, menu_width: f32,
) -> Rectangle {
    let margin = MENU_MARGIN;
    let mut width = menu_width.max(anchor.width);
    let right = (window.width - margin).max(margin);
    let mut x = anchor.x;
    if x + width > right {
        x = (right - width).max(margin);
    }
    if x + width > right {
        width = (right - x).max(0.0);
    }
    let bottom = (window.height - margin).max(margin);
    let below = anchor.y + anchor.height;
    let space_below = (bottom - below).max(0.0);
    let space_above = (anchor.y - margin).max(0.0);
    let content_height = content_height.max(0.0);
    let (mut y, mut height) = if content_height <= space_below {
        (below, content_height)
    } else if content_height <= space_above {
        (anchor.y - content_height, content_height)
    } else if space_below >= space_above {
        (below, space_below)
    } else {
        (anchor.y - space_above, space_above)
    };
    if y < margin {
        y = margin;
    }
    if y + height > bottom {
        height = (bottom - y).max(0.0);
    }
    Rectangle {
        x,
        y,
        width,
        height,
    }
}

fn choice_button(theme: &Theme, status: ButtonStatus) -> button_style::Style {
    choice_button_paint(theme, status, false)
}

fn choice_button_focused(
    theme: &Theme, status: ButtonStatus,
) -> button_style::Style {
    choice_button_paint(theme, status, true)
}

fn choice_button_paint(
    theme: &Theme, status: ButtonStatus, focused: bool,
) -> button_style::Style {
    let palette = theme.extended_palette();
    let border_color = if focused {
        palette.primary.strong.color
    } else {
        match status {
            ButtonStatus::Hovered | ButtonStatus::Pressed => {
                palette.primary.strong.color
            }
            ButtonStatus::Active | ButtonStatus::Disabled => {
                palette.background.strong.color
            }
        }
    };
    button_style::Style {
        background: Some(Background::Color(palette.background.base.color)),
        text_color: palette.background.base.text,
        border: Border {
            color: border_color,
            width: 2.0,
            radius: 2.0.into(),
        },
        ..button_style::Style::default()
    }
}

fn menu_row_style(theme: &Theme, status: ButtonStatus) -> button_style::Style {
    let palette = theme.extended_palette();
    let pair = match status {
        ButtonStatus::Hovered | ButtonStatus::Pressed => palette.primary.weak,
        ButtonStatus::Active | ButtonStatus::Disabled => {
            palette.background.base
        }
    };
    button_style::Style {
        background: Some(Background::Color(pair.color)),
        text_color: pair.text,
        border: border::rounded(0),
        ..button_style::Style::default()
    }
}

fn menu_panel(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(palette.background.base.color.into()),
        text_color: Some(palette.background.base.text),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 4.0.into(),
        },
        ..container::Style::default()
    }
}

/// Records a click on a form field without eating the child's event.
///
/// `mouse_area` drops `on_press` when the child captures the click. Text
/// inputs and menu buttons do capture it, so the field index would never
/// update and the next Tab would leave from the wrong place.
struct FieldAnchor<'a> {
    window: window::Id,
    index: usize,
    content: Element<'a, Message>,
}

fn field_anchor<'a>(
    window: window::Id, index: usize, content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Element::from(FieldAnchor {
        window,
        index,
        content: content.into(),
    })
}

impl<'a> Widget<Message, Theme, iced::Renderer> for FieldAnchor<'a> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &self, tree: &mut Tree, renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &self, tree: &mut Tree, layout: layout::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content.as_widget().operate(
            &mut tree.children[0],
            layout,
            renderer,
            operation,
        );
    }

    fn on_event(
        &mut self, tree: &mut Tree, event: iced::Event,
        layout: layout::Layout<'_>, cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>, viewport: &Rectangle,
    ) -> event::Status {
        let status = self.content.as_widget_mut().on_event(
            &mut tree.children[0],
            event.clone(),
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let pressed = matches!(
            event,
            iced::Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left
            )) | iced::Event::Touch(iced::touch::Event::FingerPressed { .. })
        );
        if pressed && cursor.is_over(layout.bounds()) {
            shell.publish(Message::FieldFocused(self.window, self.index));
        }
        status
    }

    fn mouse_interaction(
        &self, tree: &Tree, layout: layout::Layout<'_>, cursor: mouse::Cursor,
        viewport: &Rectangle, renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self, tree: &Tree, renderer: &mut iced::Renderer, theme: &Theme,
        style: &iced::advanced::renderer::Style, layout: layout::Layout<'_>,
        cursor: mouse::Cursor, viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self, tree: &'b mut Tree, layout: layout::Layout<'_>,
        renderer: &iced::Renderer, translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            translation,
        )
    }
}

impl<'a> From<FieldAnchor<'a>> for Element<'a, Message> {
    fn from(anchor: FieldAnchor<'a>) -> Self {
        Element::new(anchor)
    }
}

/// Search field plus a scrollable option list drawn above the popup.
///
/// iced 0.13's combo box menu sizes itself to the space beside its left
/// edge and can be clipped by the popup. This overlay measures the popup
/// and moves the list so the whole menu stays inside that window.
struct DropDown<'a, Message> {
    control: Element<'a, Message>,
    rows: Vec<(String, Option<Message>)>,
    on_close: Message,
}

struct MenuState {
    tree: Tree,
}

struct MenuOverlay<'a, Message> {
    anchor: Rectangle,
    content_height: f32,
    list: Element<'static, Message>,
    tree: &'a mut Tree,
    on_close: Message,
}

impl<'a, Message> Widget<Message, Theme, iced::Renderer>
    for DropDown<'a, Message>
where
    Message: Clone + 'static,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<MenuState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(MenuState {
            tree: Tree::empty(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.control)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.control));
    }

    fn size(&self) -> Size<Length> {
        self.control.as_widget().size()
    }

    fn layout(
        &self, tree: &mut Tree, renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.control
            .as_widget()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &self, tree: &mut Tree, layout: layout::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.control.as_widget().operate(
            &mut tree.children[0],
            layout,
            renderer,
            operation,
        );
    }

    fn on_event(
        &mut self, tree: &mut Tree, event: iced::Event,
        layout: layout::Layout<'_>, cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>, viewport: &Rectangle,
    ) -> event::Status {
        self.control.as_widget_mut().on_event(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        )
    }

    fn mouse_interaction(
        &self, tree: &Tree, layout: layout::Layout<'_>, cursor: mouse::Cursor,
        viewport: &Rectangle, renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.control.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self, tree: &Tree, renderer: &mut iced::Renderer, theme: &Theme,
        style: &iced::advanced::renderer::Style, layout: layout::Layout<'_>,
        cursor: mouse::Cursor, viewport: &Rectangle,
    ) {
        self.control.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self, tree: &'b mut Tree, layout: layout::Layout<'_>,
        _renderer: &iced::Renderer, translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let list = menu_element(&self.rows);
        let state = tree.state.downcast_mut::<MenuState>();
        state.tree.diff(&list);
        let bounds = layout.bounds();
        let anchor = Rectangle {
            x: bounds.x + translation.x,
            y: bounds.y + translation.y,
            width: bounds.width,
            height: bounds.height,
        };
        Some(overlay::Element::new(Box::new(MenuOverlay {
            anchor,
            content_height: self.rows.len() as f32 * MENU_ROW,
            list,
            tree: &mut state.tree,
            on_close: self.on_close.clone(),
        })))
    }
}

impl<'a, Message> From<DropDown<'a, Message>> for Element<'a, Message>
where
    Message: Clone + 'static,
{
    fn from(menu: DropDown<'a, Message>) -> Self {
        Element::new(menu)
    }
}

impl<'a, Message> Overlay<Message, Theme, iced::Renderer>
    for MenuOverlay<'a, Message>
where
    Message: Clone + 'static,
{
    fn layout(
        &mut self, renderer: &iced::Renderer, bounds: Size,
    ) -> layout::Node {
        let place = place_menu(
            self.anchor,
            bounds,
            self.content_height,
            self.anchor.width,
        );
        let limits = layout::Limits::new(
            Size::new(place.width, place.height),
            Size::new(place.width, place.height),
        );
        let node = self.list.as_widget().layout(self.tree, renderer, &limits);
        node.move_to(Point::new(place.x, place.y))
    }

    fn draw(
        &self, renderer: &mut iced::Renderer, theme: &Theme,
        style: &iced::advanced::renderer::Style, layout: layout::Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.list.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn on_event(
        &mut self, event: iced::Event, layout: layout::Layout<'_>,
        cursor: mouse::Cursor, renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
    ) -> event::Status {
        let menu_bounds = layout.bounds();
        let over_menu = cursor.is_over(menu_bounds);
        let over_anchor = cursor
            .position()
            .is_some_and(|point| self.anchor.contains(point));
        if let iced::Event::Mouse(mouse::Event::ButtonPressed(_)) = &event {
            if !over_menu && !over_anchor {
                shell.publish(self.on_close.clone());
                return event::Status::Captured;
            }
        }
        match &event {
            iced::Event::Mouse(_) | iced::Event::Touch(_) => {
                self.list.as_widget_mut().on_event(
                    self.tree,
                    event,
                    layout,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    &menu_bounds,
                )
            }
            _ => event::Status::Ignored,
        }
    }

    fn mouse_interaction(
        &self, layout: layout::Layout<'_>, cursor: mouse::Cursor,
        viewport: &Rectangle, renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.list
            .as_widget()
            .mouse_interaction(self.tree, layout, cursor, viewport, renderer)
    }
}

fn menu_element<Message: Clone + 'static>(
    rows: &[(String, Option<Message>)],
) -> Element<'static, Message> {
    let mut list = column![].spacing(0).width(Length::Fill);
    for (label, pick) in rows {
        if let Some(message) = pick.clone() {
            list = list.push(
                button(text(label.clone()).size(13))
                    .width(Length::Fill)
                    .padding([8, 10])
                    .on_press(message)
                    .style(menu_row_style),
            );
        } else {
            list = list.push(
                container(text(label.clone()).size(13).style(hint))
                    .width(Length::Fill)
                    .padding([8, 10]),
            );
        }
    }
    container(
        scrollable(list)
            .width(Length::Fill)
            .height(Length::Fill)
            .direction(iced::widget::scrollable::Direction::Vertical(
                iced::widget::scrollable::Scrollbar::new()
                    .width(8)
                    .scroller_width(8),
            )),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(menu_panel)
    .into()
}

fn listed<T>(
    result: Result<Vec<T>, rnaapi::errors::NaApiError>,
    choice: impl Fn(&T) -> Choice,
) -> (Vec<Choice>, Option<String>) {
    match result {
        Ok(rows) => {
            let mut options = rows.iter().map(choice).collect::<Vec<_>>();
            options.sort_by(|left, right| {
                left.label
                    .cmp(&right.label)
                    .then(left.value.cmp(&right.value))
            });
            (options, None)
        }
        Err(err) => (Vec::new(), Some(err.to_string())),
    }
}

fn plan_choice(plan: &Plan) -> Choice {
    let name = plan.plan.trim();
    let value = if name.is_empty() {
        plan.plan_id.to_string()
    } else {
        name.to_string()
    };
    let label = if plan.ram.trim().is_empty() {
        value.clone()
    } else {
        format!("{value}  ram {}", plan.ram.trim())
    };
    Choice { label, value }
}

fn image_choice(image: &Image) -> Choice {
    let name = image
        .os
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .or_else(|| {
            image
                .description
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
        })
        .unwrap_or("image");
    Choice {
        label: name.to_string(),
        value: image.id.to_string(),
    }
}

fn location_choice(row: &Location) -> Choice {
    let name = row.name.trim();
    let code = row.iata_code.trim();
    let label = match (name.is_empty(), code.is_empty()) {
        (false, false) => format!("{name}  {code}"),
        (false, true) => name.to_string(),
        (true, false) => code.to_string(),
        (true, true) => format!("location {}", row.id),
    };
    Choice {
        label,
        value: row.id.to_string(),
    }
}

fn key_choice(key: &SSHKeys) -> Choice {
    let name = key.name.trim();
    let label = if name.is_empty() {
        "ssh key".to_string()
    } else {
        name.to_string()
    };
    Choice {
        label,
        value: key.id.to_string(),
    }
}

async fn load_catalog(client: Arc<NaClient>) -> Catalog {
    let client = client.as_ref();
    let (plans, images, locations, keys) = tokio::join!(
        Plan::list(client),
        Image::list(client),
        Location::list(client),
        SSHKeys::list(client),
    );
    let (plans, plan_error) = listed(plans, plan_choice);
    let (images, image_error) = listed(images, image_choice);
    let (locations, location_error) = listed(locations, location_choice);
    let (keys, key_error) = listed(keys, key_choice);
    let errors = [plan_error, image_error, location_error, key_error]
        .into_iter()
        .flatten()
        .collect();
    Catalog {
        plans,
        images,
        locations,
        keys,
        errors,
    }
}

async fn pick_key_file() -> Result<Option<String>, String> {
    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("SSH public key")
            .pick_file()
    })
    .await
    .map_err(|err| err.to_string())?;
    let Some(path) = picked else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&path).map_err(|err| err.to_string())?;
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("public key file is empty".into());
    }
    Ok(Some(text))
}

fn prompt_val<'a>(prompt: &'a DeskPrompt, label: &str) -> &'a str {
    prompt
        .fields
        .iter()
        .find(|field| field.label == label)
        .map(|field| field.value.as_str())
        .unwrap_or("")
}

fn required_text(value: &str, label: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("{label} is required"));
    }
    Ok(value.to_string())
}

fn optional_text(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn optional_i64(value: &str, label: &str) -> Result<Option<i64>, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    value
        .parse()
        .map(Some)
        .map_err(|_| format!("{label} must be a number"))
}

fn required_u32(value: &str, label: &str) -> Result<u32, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("{label} is required"));
    }
    value
        .parse()
        .map_err(|_| format!("{label} must be a number"))
}

async fn run_action(
    client: Arc<NaClient>, action: DeskAction, fields: Vec<(String, String)>,
) -> Result<String, String> {
    let client = client.as_ref();
    let val = |label: &str| {
        fields
            .iter()
            .find(|(name, _)| name == label)
            .map(|(_, value)| value.as_str())
            .unwrap_or("")
    };
    match action {
        DeskAction::Power {
            verb,
            mbpkgid,
            is_virtual,
        } => {
            let force = match val("force").trim() {
                "" => None,
                "true" | "1" | "yes" => Some(true),
                _ => Some(false),
            };
            if is_virtual {
                let body = ServerPower { force };
                let value = match verb {
                    "on" => Server::start(client, mbpkgid, &body).await,
                    "off" => Server::shutdown(client, mbpkgid, &body).await,
                    _ => Server::reboot(client, mbpkgid, &body).await,
                }
                .map_err(|err| err.to_string())?;
                Ok(format!("{verb}  {value}"))
            } else {
                let body = DedicatedAction {
                    force,
                    password: None,
                };
                let result = match verb {
                    "on" => MetalServer::start(client, mbpkgid, &body).await,
                    "off" => {
                        MetalServer::shutdown(client, mbpkgid, &body).await
                    }
                    _ => MetalServer::reboot(client, mbpkgid, &body).await,
                };
                result.map_err(|err| err.to_string())?;
                Ok(format!("{verb}  {mbpkgid}"))
            }
        }
        DeskAction::CreateServer => {
            for label in ["fqdn", "plan", "location", "image", "ssh key"] {
                if val(label).trim().is_empty() {
                    return Err(format!("{label} is required"));
                }
            }
            let created = Server::buy(
                client,
                &ServerBuildRequest {
                    plan: optional_text(val("plan")),
                    location: optional_i64(val("location"), "location")?,
                    image: optional_i64(val("image"), "image")?,
                    fqdn: optional_text(val("fqdn")),
                    ssh_key_id: optional_i64(val("ssh key"), "ssh key")?,
                    ..ServerBuildRequest::default()
                },
            )
            .await
            .map_err(|err| err.to_string())?;
            Ok(format!("server created: mbpkgid {}", created.mbpkgid))
        }
        DeskAction::Rebuild { mbpkgid, fqdn } => {
            let created = Server::rebuild(
                client,
                mbpkgid,
                &ServerBuildRequest {
                    plan: optional_text(val("plan")),
                    location: optional_i64(val("location"), "location")?,
                    image: optional_i64(val("image"), "image")?,
                    fqdn: optional_text(val("fqdn")),
                    ssh_key_id: optional_i64(val("ssh key"), "ssh key")?,
                    ..ServerBuildRequest::default()
                },
            )
            .await
            .map_err(|err| err.to_string())?;
            Ok(format!(
                "server rebuilt: {fqdn} mbpkgid {}",
                created.mbpkgid
            ))
        }
        DeskAction::DeleteServer { mbpkgid, fqdn } => {
            let typed = required_text(val("hostname"), "hostname")?;
            if typed != fqdn.trim() {
                return Err("hostname does not match".into());
            }
            Server::delete(client, mbpkgid, &DeleteServer::default())
                .await
                .map_err(|err| err.to_string())?;
            Ok(format!("server deleted: {fqdn} mbpkgid {mbpkgid}"))
        }
        DeskAction::CancelServer { mbpkgid, fqdn } => {
            let typed = required_text(val("hostname"), "hostname")?;
            if typed != fqdn.trim() {
                return Err("hostname does not match".into());
            }
            let cancel_type = required_text(val("cancel_type"), "cancel_type")?;
            if cancel_type != "Immediate"
                && cancel_type != "End of Billing Period"
            {
                return Err("cancel_type is required".into());
            }
            if val("agree").trim() != "true" {
                return Err(
                    "I understand that my server and its data will be destroyed."
                        .into(),
                );
            }
            Package::cancel(
                client,
                &CancelPackage {
                    mbpkgid: i64::from(mbpkgid),
                    domu_package: None,
                    comments: None,
                    cancel_type,
                    agree: true,
                    password: None,
                },
            )
            .await
            .map_err(|err| err.to_string())?;
            Ok(format!("package canceled: {fqdn} mbpkgid {mbpkgid}"))
        }
        DeskAction::NewKey => {
            let name = required_text(val("name"), "name")?;
            let ssh_key = required_text(val("public key"), "public key")?;
            let created =
                SSHKeys::create(client, &SshKeyBody { name, ssh_key })
                    .await
                    .map_err(|err| err.to_string())?;
            Ok(format!(
                "ID: {}, Name: {}, Fingerprint: {}",
                created.id, created.name, created.fingerprint
            ))
        }
        DeskAction::UpdateKey { id } => {
            let name = required_text(val("name"), "name")?;
            let ssh_key = required_text(val("public key"), "public key")?;
            let updated =
                SSHKeys::update(client, id, &SshKeyBody { name, ssh_key })
                    .await
                    .map_err(|err| err.to_string())?;
            Ok(format!("ssh key updated: {}", updated.name))
        }
        DeskAction::DeleteKey { id, name } => {
            SSHKeys::delete(client, id)
                .await
                .map_err(|err| err.to_string())?;
            Ok(format!("ssh key deleted: {name}"))
        }
        DeskAction::CreateZone => {
            let name = required_text(val("name"), "name")?;
            let zone_type =
                optional_text(val("type")).unwrap_or_else(|| "NATIVE".into());
            let zone = Zone::create(
                client,
                &ZoneBody {
                    name,
                    zone_type,
                    ip: optional_text(val("ip")),
                },
            )
            .await
            .map_err(|err| err.to_string())?;
            Ok(format!("zone created: {}", zone.name))
        }
        DeskAction::DeleteZone { id, name } => {
            Zone::delete(client, id)
                .await
                .map_err(|err| err.to_string())?;
            Ok(format!("zone deleted: {name}"))
        }
        DeskAction::CreateRecord { domain_id, zone } => {
            let record = Record::create(
                client,
                &RecordBody {
                    domain_id,
                    name: optional_text(val("name")),
                    record_type: required_text(val("type"), "type")?,
                    record_content: required_text(val("content"), "content")?,
                    ttl: optional_i64(val("ttl"), "ttl")?,
                    prio: optional_i64(val("prio"), "prio")?,
                },
            )
            .await
            .map_err(|err| err.to_string())?;
            Ok(format!(
                "record created: {} {} in {zone}",
                record.name, record.record_type
            ))
        }
        DeskAction::UpdateRecord { domain_id, zone } => {
            let id = i64::from(required_u32(val("id"), "id")?);
            let record = Record::update(
                client,
                &RecordUpdate {
                    id,
                    domain_id,
                    name: optional_text(val("name")),
                    record_type: required_text(val("type"), "type")?,
                    record_content: required_text(val("content"), "content")?,
                    ttl: optional_i64(val("ttl"), "ttl")?,
                    prio: optional_i64(val("prio"), "prio")?,
                },
            )
            .await
            .map_err(|err| err.to_string())?;
            Ok(format!(
                "record updated: {} {} in {zone}",
                record.name, record.record_type
            ))
        }
        DeskAction::DeleteRecord { .. } => Err("record id is required".into()),
        DeskAction::ConfirmDeleteRecord { id, name, zone } => {
            Record::delete(client, id)
                .await
                .map_err(|err| err.to_string())?;
            Ok(format!("record deleted: {name} in {zone}"))
        }
    }
}

const LOG_KEEP: usize = 1000;

fn push_log(log: &mut Vec<LogLine>, text: String, error: bool) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return String::new();
    }
    let text = if error || flat.chars().count() <= 160 {
        flat
    } else {
        let mut out: String = flat.chars().take(159).collect();
        out.push('…');
        out
    };
    log.push(LogLine {
        error,
        text: text.clone(),
    });
    if log.len() > LOG_KEEP {
        let extra = log.len() - LOG_KEEP;
        log.drain(..extra);
    }
    text
}

fn loaded_line(plural: &str, count: usize) -> String {
    let word = if count == 1 {
        plural.trim_end_matches('s')
    } else {
        plural
    };
    format!("loaded {count} {word}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_wraps_forward_and_back_through_every_field() {
        assert_eq!(next_focus(0, 5, true), 1);
        assert_eq!(next_focus(4, 5, true), 0);
        assert_eq!(next_focus(0, 5, false), 4);
        assert_eq!(next_focus(2, 5, false), 1);
        assert_eq!(next_focus(0, 1, true), 0);
        assert_eq!(next_focus(0, 1, false), 0);
        assert_eq!(next_focus(3, 0, true), 0);
    }

    #[test]
    fn popup_forms_tab_in_field_order() {
        let server = build_server_prompt(
            "Create server",
            "Create server",
            DeskAction::CreateServer,
        );
        assert_eq!(
            labels(&server),
            ["fqdn", "plan", "location", "image", "ssh key"]
        );
        let record = record_prompt(
            "New record",
            "New record",
            false,
            DeskAction::CreateRecord {
                domain_id: 1,
                zone: "example.com".into(),
            },
        );
        assert_eq!(labels(&record), ["name", "type", "content", "ttl", "prio"]);
        let update = record_prompt(
            "Update record",
            "Update record",
            true,
            DeskAction::UpdateRecord {
                domain_id: 1,
                zone: "example.com".into(),
            },
        );
        assert_eq!(
            labels(&update),
            ["id", "name", "type", "content", "ttl", "prio"]
        );
        let key = build_prompt(
            "New key",
            "New key",
            &["name", "public key"],
            DeskAction::NewKey,
        );
        assert_eq!(labels(&key), ["name", "public key"]);
        assert_eq!(server.focus, 0);
        assert_eq!(CONFIGURE_FIELDS, 4);
    }

    fn labels(prompt: &DeskPrompt) -> Vec<&str> {
        prompt
            .fields
            .iter()
            .map(|field| field.label.as_str())
            .collect()
    }

    #[test]
    fn configure_window_is_fixed_and_wide_enough_for_a_long_key() {
        assert!(CONFIGURE_WIDTH >= CONFIGURE_MIN_WIDTH);
        assert!(CONFIGURE_WIDTH > CONFIGURE_KEY_GLYPHS * 16.0);
        assert_eq!(
            CONFIGURE_WIDTH,
            CONFIGURE_KEY_GLYPHS * 16.0
                + CONFIGURE_FORM_PADDING
                + CONFIGURE_FIELD_PADDING
                + CONFIGURE_ROOM_PAST_LAST
        );
        let short = configure_window();
        let typed = configure_window();
        assert_eq!(short.size, typed.size);
        assert_eq!(
            short.size,
            iced::Size::new(CONFIGURE_WIDTH, CONFIGURE_HEIGHT)
        );
        assert!(short.resizable);
        assert_eq!(short.min_size, Some(short.size));
        assert!(CONFIGURE_HEIGHT >= 400.0);
    }

    #[test]
    fn vertical_split_drag_changes_pane_widths() {
        let mut panes = desk_panes(0.42);
        let split = match panes.layout() {
            pane_grid::Node::Split {
                id, axis, ratio, ..
            } => {
                assert_eq!(*axis, pane_grid::Axis::Vertical);
                assert!((*ratio - 0.42).abs() < f32::EPSILON);
                *id
            }
            pane_grid::Node::Pane(_) => panic!("expected a vertical split"),
        };
        let before = pane_widths(&panes);
        apply_pane_resize(&mut panes, split, 0.70);
        let after = pane_widths(&panes);
        assert!(
            after.0 > before.0,
            "list pane did not grow: {before:?} -> {after:?}"
        );
        assert!(
            after.1 < before.1,
            "detail pane did not shrink: {before:?} -> {after:?}"
        );
        apply_pane_resize(&mut panes, split, 0.01);
        assert!((split_ratio(&panes) - 0.18).abs() < 0.001);
        apply_pane_resize(&mut panes, split, 0.99);
        assert!((split_ratio(&panes) - 0.82).abs() < 0.001);
    }

    #[test]
    fn cancel_restores_tab_row_pane_and_split() {
        let mut panes = desk_panes(0.42);
        let split = match panes.layout() {
            pane_grid::Node::Split { id, .. } => *id,
            pane_grid::Node::Pane(_) => panic!("expected a split"),
        };
        apply_pane_resize(&mut panes, split, 0.70);
        let place = Place {
            tab: TabId::Dns,
            pane: PaneId::Bandwidth,
            server: Some(4),
            key: Some(1),
            location: None,
            zone: Some(2),
            split: 0.42,
            banner: "kept".into(),
            banner_error: false,
        };
        let mut tab = TabId::Logs;
        let mut pane = PaneId::Jobs;
        let mut server = None;
        let mut key = None;
        let mut location = Some(9);
        let mut zone = None;
        let mut banner = String::from("drifted");
        let mut banner_error = true;
        restore_navigation(
            &mut tab,
            &mut pane,
            &mut server,
            &mut key,
            &mut location,
            &mut zone,
            &mut banner,
            &mut banner_error,
            &mut panes,
            &place,
        );
        assert_eq!(tab, TabId::Dns);
        assert_eq!(pane, PaneId::Bandwidth);
        assert_eq!(server, Some(4));
        assert_eq!(key, Some(1));
        assert_eq!(location, None);
        assert_eq!(zone, Some(2));
        assert_eq!(banner, "kept");
        assert!(!banner_error);
        assert!((split_ratio(&panes) - 0.42).abs() < 0.001);
    }

    #[test]
    fn log_keeps_results_and_errors() {
        let mut log = Vec::new();
        push_log(&mut log, "loaded 2 servers".into(), false);
        push_log(&mut log, "hostname does not match".into(), true);
        assert_eq!(log.len(), 2);
        assert!(!log[0].error);
        assert_eq!(log[0].text, "loaded 2 servers");
        assert!(log[1].error);
        assert_eq!(log[1].text, "hostname does not match");
    }

    fn split_ratio(panes: &pane_grid::State<Side>) -> f32 {
        match panes.layout() {
            pane_grid::Node::Split { ratio, .. } => *ratio,
            pane_grid::Node::Pane(_) => panic!("expected a split"),
        }
    }

    #[test]
    fn menu_opens_upward_when_it_would_pass_the_bottom() {
        let anchor = Rectangle {
            x: 16.0,
            y: 300.0,
            width: 200.0,
            height: 32.0,
        };
        let placed = place_menu(anchor, Size::new(400.0, 400.0), 200.0, 200.0);
        assert!((placed.y - 100.0).abs() < 0.01, "{}", placed.y);
        assert!((placed.height - 200.0).abs() < 0.01);
        assert!(placed.y + placed.height <= anchor.y + 0.01);
    }

    #[test]
    fn menu_shifts_left_when_it_would_pass_the_right_edge() {
        let anchor = Rectangle {
            x: 150.0,
            y: 40.0,
            width: 80.0,
            height: 32.0,
        };
        let placed = place_menu(anchor, Size::new(200.0, 400.0), 34.0, 80.0);
        assert!(placed.x + placed.width <= 200.0 - MENU_MARGIN + 0.01);
        assert!(placed.x < anchor.x);
        assert!((placed.width - 80.0).abs() < 0.01);
    }

    #[test]
    fn menu_shrinks_to_the_taller_side_when_neither_fits() {
        let anchor = Rectangle {
            x: 16.0,
            y: 40.0,
            width: 200.0,
            height: 32.0,
        };
        let placed = place_menu(anchor, Size::new(400.0, 200.0), 300.0, 200.0);
        let below = anchor.y + anchor.height;
        assert!((placed.y - below).abs() < 0.01, "{}", placed.y);
        assert!(placed.height < 300.0);
        assert!(placed.y + placed.height <= 200.0 - MENU_MARGIN + 0.01);
    }

    #[test]
    fn catalog_choices_keep_the_value_buy_sends() {
        let plan = plan_choice(&Plan {
            plan_id: 7,
            plan: "VR1x2".into(),
            ram: "2048".into(),
            disk: "40".into(),
            transfer: "1".into(),
            price: "2".into(),
            available: 1.0,
        });
        assert_eq!(plan.value, "VR1x2");
        assert!(plan.label.contains("VR1x2"));
        assert!(plan.label.contains("2048"));
        assert!(!plan.value.contains("2048"));

        let image = image_choice(&Image {
            id: 55,
            os: Some("Ubuntu 24.04".into()),
            description: Some("linux".into()),
            size: None,
            subtype: None,
            created: None,
            category: None,
            updated: None,
            iso: None,
            bits: None,
            tech: None,
            icon: None,
            private: None,
        });
        assert_eq!(image.label, "Ubuntu 24.04");
        assert_eq!(image.value, "55");

        let location = location_choice(&Location {
            id: 42,
            name: "Ashburn".into(),
            iata_code: "IAD".into(),
            continent: "NA".into(),
            flag: "us".into(),
            latitude: "0".into(),
            longitude: "0".into(),
            disabled: 0,
            status: Vec::new(),
        });
        assert_eq!(location.label, "Ashburn  IAD");
        assert_eq!(location.value, "42");

        let key = key_choice(&SSHKeys {
            id: 12,
            ssh_key: "ssh-ed25519 AAAA".into(),
            fingerprint: "SHA256:ab".into(),
            name: "laptop".into(),
        });
        assert_eq!(key.label, "laptop");
        assert_eq!(key.value, "12");

        let options = [
            Choice {
                label: "Ashburn  IAD".into(),
                value: "42".into(),
            },
            Choice {
                label: "Amsterdam  AMS".into(),
                value: "7".into(),
            },
        ];
        let filtered = filter_choices(&options, "iad");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].value, "42");
    }

    #[test]
    fn cancel_type_choices_match_rnatui() {
        let field = menu_field(
            "cancel_type",
            ["Immediate", "End of Billing Period"]
                .into_iter()
                .map(|value| Choice {
                    label: value.to_string(),
                    value: value.to_string(),
                })
                .collect(),
            false,
        );
        let FieldKind::Menu {
            options, loaded, ..
        } = field.kind
        else {
            panic!("cancel_type is a menu");
        };
        assert!(loaded);
        assert_eq!(
            options
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            ["Immediate", "End of Billing Period"]
        );
    }

    #[test]
    fn a_refresh_keeps_the_selected_id_when_rows_change() {
        let rows = [10_u32, 30, 40];
        assert_eq!(resolve_index(&rows, Some(30), |id| *id), Some(1));
        let grown = [10_u32, 20, 30, 40];
        assert_eq!(resolve_index(&grown, Some(30), |id| *id), Some(2));
        let removed = [10_u32, 40];
        assert_eq!(resolve_index(&removed, Some(30), |id| *id), Some(0));
        let empty: [u32; 0] = [];
        assert_eq!(resolve_index(&empty, Some(30), |id| *id), None);
        assert_eq!(resolve_index(&rows, None, |id| *id), Some(0));
    }

    fn pane_widths(panes: &pane_grid::State<Side>) -> (f32, f32) {
        let regions = panes
            .layout()
            .pane_regions(8.0, iced::Size::new(1000.0, 400.0));
        let widths: Vec<f32> =
            regions.values().map(|region| region.width).collect();
        assert_eq!(widths.len(), 2);
        (widths[0], widths[1])
    }
}
