// Copyright (C) 2026 Dennis Durling
// This file is part of RNAAPI Rust API Client Library, licensed
// under the GNU General Public License v3.0
//! Desktop window for the NetActuate API, built on the `rnaapi` crate.
//!
//! The sections match `rnatui`. The window opens on Servers. Tabs are
//! Servers, SSH keys, Locations, DNS, and Account. On Servers the actions
//! are Create server, On, Off, Reboot, Rebuild, Terminate, and Cancel.
//! The selected server also has Jobs, Address, and Bandwidth.
//!
//! `API_KEY` is required. `API_ADDRESS` is optional and defaults to
//! `https://vapi2.netactuate.com/api/`.

use std::future::Future;
use std::sync::Arc;

use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Element, Length, Task};
use rnaapi::config::Settings;
use rnaapi::endpoints::{
    Details, IPv4, IPv6, Image, Invoices, Location, MetalServer, MonthlyBw,
    SSHKeys, Server, Sizes, SrvJob, SrvStatus, Zone,
};
use rnaapi::NaClient;

fn main() -> iced::Result {
    iced::application("rnadesk", App::update, App::view).run_with(App::boot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabId {
    Servers,
    SshKeys,
    Locations,
    Dns,
    Account,
}

impl TabId {
    fn label(self) -> &'static str {
        match self {
            TabId::Servers => "Servers",
            TabId::SshKeys => "SSH keys",
            TabId::Locations => "Locations",
            TabId::Dns => "DNS",
            TabId::Account => "Account",
        }
    }

    const ALL: [TabId; 5] = [
        TabId::Servers,
        TabId::SshKeys,
        TabId::Locations,
        TabId::Dns,
        TabId::Account,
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

    fn header(self) -> &'static str {
        match self {
            PaneId::Jobs => "id  inserted  status  command",
            PaneId::Address => "kind  ip  netmask  gateway  reverse",
            PaneId::Bandwidth => "date  rx  tx",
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

struct App {
    host: String,
    banner: String,
    client: Option<Arc<NaClient>>,
    tab: TabId,
    pane: PaneId,
    servers: Vec<DeskServer>,
    server: Option<usize>,
    jobs: Vec<String>,
    addresses: Vec<String>,
    bandwidth: Vec<String>,
    keys: Vec<KeyRow>,
    key: Option<usize>,
    locations: Vec<LocRow>,
    location: Option<usize>,
    location_detail: Option<Detail>,
    zones: Vec<ZoneListRow>,
    zone: Option<usize>,
    zone_detail: Option<Detail>,
    account: Option<Detail>,
}

#[derive(Debug, Clone)]
enum Message {
    Boot(Result<Boot, String>),
    Tab(TabId),
    Pane(PaneId),
    Server(usize),
    ServerPane(Result<PaneData, String>),
    Key(usize),
    Keys(Result<Vec<KeyRow>, String>),
    Location(usize),
    Locations(Result<Vec<LocRow>, String>),
    LocationDetail(Result<Detail, String>),
    Zone(usize),
    Zones(Result<Vec<ZoneListRow>, String>),
    ZoneDetail(Result<Detail, String>),
    Account(Result<Detail, String>),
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
    jobs: Vec<String>,
    addresses: Vec<String>,
    bandwidth: Vec<String>,
}

impl App {
    fn boot() -> (Self, Task<Message>) {
        let host = Settings::new()
            .map(|settings| api_host(&settings.api_url))
            .unwrap_or_else(|_| api_host(Settings::API_ADDRESS));
        (
            Self {
                host,
                banner: String::new(),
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
            },
            Task::perform(load_boot(), Message::Boot),
        )
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Boot(result) => match result {
                Ok(boot) => {
                    self.host = boot.host;
                    self.client = Some(boot.client);
                    self.servers = boot.servers;
                    self.server = self.servers.first().map(|_| 0);
                    self.load_selected_server()
                }
                Err(err) => {
                    self.banner = err;
                    Task::none()
                }
            },
            Message::Tab(tab) => {
                self.tab = tab;
                match tab {
                    TabId::Servers => self.load_selected_server(),
                    TabId::SshKeys if self.keys.is_empty() => {
                        self.fetch(load_keys, Message::Keys)
                    }
                    TabId::Locations if self.locations.is_empty() => {
                        self.fetch(load_locations, Message::Locations)
                    }
                    TabId::Dns if self.zones.is_empty() => {
                        self.fetch(load_zones, Message::Zones)
                    }
                    TabId::Account if self.account.is_none() => {
                        self.fetch(load_account, Message::Account)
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
                if let Ok(data) = result
                    && self.selected_server().is_some_and(|server| {
                        server.mbpkgid == data.mbpkgid
                    })
                {
                    if let Some(status) = data.status
                        && let Some(index) = self.server
                        && let Some(server) = self.servers.get_mut(index)
                    {
                        server.status = status;
                    }
                    self.jobs = data.jobs;
                    self.addresses = data.addresses;
                    self.bandwidth = data.bandwidth;
                }
                Task::none()
            }
            Message::Key(index) => {
                self.key = Some(index);
                Task::none()
            }
            Message::Keys(result) => {
                match result {
                    Ok(rows) => {
                        self.keys = rows;
                        self.key = self.keys.first().map(|_| 0);
                    }
                    Err(err) => self.banner = err,
                }
                Task::none()
            }
            Message::Location(index) => {
                self.location = Some(index);
                self.location_detail = None;
                let Some(id) = self.locations.get(index).map(|row| row.id)
                else {
                    return Task::none();
                };
                self.fetch(move |client| load_location(client, id), Message::LocationDetail)
            }
            Message::Locations(result) => {
                match result {
                    Ok(rows) => {
                        self.locations = rows;
                        self.location = self.locations.first().map(|_| 0);
                    }
                    Err(err) => self.banner = err,
                }
                if let Some(index) = self.location {
                    return self.update(Message::Location(index));
                }
                Task::none()
            }
            Message::LocationDetail(result) => {
                match result {
                    Ok(detail) => self.location_detail = Some(detail),
                    Err(err) => self.banner = err,
                }
                Task::none()
            }
            Message::Zone(index) => {
                self.zone = Some(index);
                self.zone_detail = None;
                let Some(id) = self.zones.get(index).map(|row| row.id) else {
                    return Task::none();
                };
                self.fetch(move |client| load_zone(client, id), Message::ZoneDetail)
            }
            Message::Zones(result) => {
                match result {
                    Ok(rows) => {
                        self.zones = rows;
                        self.zone = self.zones.first().map(|_| 0);
                    }
                    Err(err) => self.banner = err,
                }
                if let Some(index) = self.zone {
                    return self.update(Message::Zone(index));
                }
                Task::none()
            }
            Message::ZoneDetail(result) => {
                match result {
                    Ok(detail) => self.zone_detail = Some(detail),
                    Err(err) => self.banner = err,
                }
                Task::none()
            }
            Message::Account(result) => {
                match result {
                    Ok(detail) => self.account = Some(detail),
                    Err(err) => self.banner = err,
                }
                Task::none()
            }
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

    fn fetch<T, F, Fut>(
        &self, load: F, wrap: fn(Result<T, String>) -> Message,
    ) -> Task<Message>
    where
        T: Send + 'static,
        F: FnOnce(Arc<NaClient>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        let Some(client) = self.client.clone() else {
            return Task::none();
        };
        Task::perform(load(client), wrap)
    }

    fn view(&self) -> Element<'_, Message> {
        let tabs = row(TabId::ALL.map(|tab| {
            button(text(tab.label()))
                .on_press(Message::Tab(tab))
                .into()
        }))
        .spacing(8);
        let commands = command_row(self.tab);
        let body = match self.tab {
            TabId::Servers => self.servers_view(),
            TabId::SshKeys => self.keys_view(),
            TabId::Locations => self.locations_view(),
            TabId::Dns => self.zones_view(),
            TabId::Account => self.account_view(),
        };
        let banner = if self.banner.is_empty() {
            text(format!("api  {}", self.host))
        } else {
            text(self.banner.clone())
        };
        container(column![tabs, commands, body, banner].spacing(8).padding(8))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn servers_view(&self) -> Element<'_, Message> {
        let mut list = column![text("mbpkgid  fqdn  kind  state")].spacing(2);
        for (index, server) in self.servers.iter().enumerate() {
            list = list.push(
                button(text(format!(
                    "{}  {}  {}  {}",
                    server.mbpkgid, server.fqdn, server.kind, server.state
                )))
                .on_press(Message::Server(index)),
            );
        }
        if self.servers.is_empty() {
            list = list.push(text("none"));
        }
        let detail = match self.selected_server() {
            Some(server) => server_detail(server),
            None => column![text("Select a server")].into(),
        };
        let panes = row(PaneId::ALL.map(|pane| {
            button(text(pane.label()))
                .on_press(Message::Pane(pane))
                .into()
        }))
        .spacing(8);
        let lines = match self.pane {
            PaneId::Jobs => &self.jobs,
            PaneId::Address => &self.addresses,
            PaneId::Bandwidth => &self.bandwidth,
        };
        let mut pane_body = column![text(self.pane.header())].spacing(2);
        if lines.is_empty() {
            pane_body = pane_body.push(text("none"));
        }
        for line in lines {
            pane_body = pane_body.push(text(line.clone()));
        }
        row![
            scrollable(list).width(Length::FillPortion(1)),
            scrollable(
                column![detail, panes, pane_body]
                    .spacing(8)
                    .width(Length::Fill)
            )
            .width(Length::FillPortion(1)),
        ]
        .spacing(12)
        .height(Length::Fill)
        .into()
    }

    fn keys_view(&self) -> Element<'_, Message> {
        let mut list = column![text("name  id")].spacing(2);
        for (index, key) in self.keys.iter().enumerate() {
            list = list.push(
                button(text(format!("{}  {}", key.name, key.id)))
                    .on_press(Message::Key(index)),
            );
        }
        if self.keys.is_empty() {
            list = list.push(text("none"));
        }
        let detail = if let Some(key) = self.key.and_then(|index| self.keys.get(index))
        {
            column![
                text(key.name.clone()),
                text(format!("ssh key {}", key.id)),
                field("name", &key.name),
                field("id", &key.id.to_string()),
                field("fingerprint", &short_fingerprint(&key.fingerprint)),
            ]
            .spacing(2)
        } else {
            column![text("SSH keys")]
        };
        row![
            scrollable(list).width(Length::FillPortion(1)),
            scrollable(detail).width(Length::FillPortion(1)),
        ]
        .height(Length::Fill)
        .into()
    }

    fn locations_view(&self) -> Element<'_, Message> {
        let mut list = column![text("id  name  continent")].spacing(2);
        for (index, row) in self.locations.iter().enumerate() {
            list = list.push(
                button(text(format!(
                    "{}  {}  {}",
                    row.id, row.name, row.continent
                )))
                .on_press(Message::Location(index)),
            );
        }
        if self.locations.is_empty() {
            list = list.push(text("none"));
        }
        let detail = self
            .location_detail
            .as_ref()
            .map(detail_column)
            .unwrap_or_else(|| {
                self.location
                    .and_then(|index| self.locations.get(index))
                    .map(|row| {
                        column![
                            text(row.name.clone()),
                            text(format!("location {}", row.id)),
                            field("id", &row.id.to_string()),
                            field("name", &row.name),
                            field("iata", &row.iata),
                            field("continent", &row.continent),
                        ]
                        .spacing(2)
                    })
                    .unwrap_or_else(|| column![text("Select a row")])
            });
        row![
            scrollable(list).width(Length::FillPortion(1)),
            scrollable(detail).width(Length::FillPortion(1)),
        ]
        .height(Length::Fill)
        .into()
    }

    fn zones_view(&self) -> Element<'_, Message> {
        let mut list = column![text("id  name  type")].spacing(2);
        for (index, row) in self.zones.iter().enumerate() {
            list = list.push(
                button(text(format!(
                    "{}  {}  {}",
                    row.id, row.name, row.zone_type
                )))
                .on_press(Message::Zone(index)),
            );
        }
        if self.zones.is_empty() {
            list = list.push(text("none"));
        }
        let detail = self
            .zone_detail
            .as_ref()
            .map(detail_column)
            .unwrap_or_else(|| {
                self.zone
                    .and_then(|index| self.zones.get(index))
                    .map(|row| {
                        column![
                            text(row.name.clone()),
                            text(format!("zone {}", row.id)),
                            field("id", &row.id.to_string()),
                            field("name", &row.name),
                            field("type", &row.zone_type),
                        ]
                        .spacing(2)
                    })
                    .unwrap_or_else(|| column![text("Select a row")])
            });
        row![
            scrollable(list).width(Length::FillPortion(1)),
            scrollable(detail).width(Length::FillPortion(1)),
        ]
        .height(Length::Fill)
        .into()
    }

    fn account_view(&self) -> Element<'_, Message> {
        scrollable(
            self.account
                .as_ref()
                .map(detail_column)
                .unwrap_or_else(|| {
                    column![text("Account"), text("account")].spacing(2)
                }),
        )
        .height(Length::Fill)
        .into()
    }
}

fn command_row(tab: TabId) -> Element<'static, Message> {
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
        TabId::Locations | TabId::Account => &[],
    };
    row(labels
        .iter()
        .map(|label| button(text(*label)).into()))
    .spacing(8)
    .into()
}

fn server_detail(server: &DeskServer) -> Element<'_, Message> {
    let mut lines = column![
        text(server.fqdn.clone()),
        text(format!("server {}", server.mbpkgid)),
        field("fqdn", &server.fqdn),
        field("mbpkgid", &server.mbpkgid.to_string()),
        field(
            "kind",
            &format!("{}  {}", server.kind, server.kind_command),
        ),
        field("state", &server.state),
        field("status", &server.status),
        field("ip", &server.ip),
        field("location", &server.location),
    ]
    .spacing(2);
    if !server.uptime.is_empty() {
        lines = lines.push(field("uptime", &server.uptime));
    }
    if !server.ipv6.is_empty() {
        lines = lines.push(field("ipv6", &server.ipv6));
    }
    if !server.cpu.is_empty() {
        lines = lines.push(field("cpu", &server.cpu));
    }
    if !server.ram.is_empty() {
        lines = lines.push(field("ram", &server.ram));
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
    text(format!("{label}  {value}")).into()
}

fn detail_column(detail: &Detail) -> iced::widget::Column<'_, Message> {
    let mut lines = column![
        text(detail.title.clone()),
        text(detail.subtitle.clone()),
    ]
    .spacing(2);
    for (label, value) in &detail.fields {
        lines = lines.push(field(label, value));
    }
    for (title, rows) in &detail.sections {
        lines = lines.push(text(title.clone()));
        for row in rows {
            lines = lines.push(text(row.clone()));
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
    let settings = Settings::new().map_err(|err| err.to_string())?;
    let host = api_host(&settings.api_url);
    let client = NaClient::new(settings.api_key, settings.api_url)
        .await
        .map_err(|err| err.to_string())?;
    Ok((Arc::new(client), host))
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
        servers.extend(rows.into_iter().map(|server| virtual_row(server, &images)));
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
                    format!(
                        "{}  {}  {}  {}",
                        job.id, job.ts_insert, job.status, job.command
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut addresses = Vec::new();
    if let Ok(rows) = v4 {
        addresses.extend(rows.iter().map(|row| {
            address_line("ipv4", &row.ip, &row.netmask, &row.gateway, &row.reverse)
        }));
    }
    if let Ok(rows) = v6 {
        addresses.extend(rows.iter().map(|row| {
            address_line("ipv6", &row.ip, &row.netmask, &row.gateway, &row.reverse)
        }));
    }
    let mut bandwidth = bandwidth.unwrap_or_default();
    bandwidth.sort_by(|left, right| left.date.cmp(&right.date));
    let bandwidth = bandwidth
        .iter()
        .map(|row| format!("{}  rx {}  tx {}", row.date, row.rx, row.tx))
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
) -> String {
    let mut line = format!("{kind}  {ip}  {netmask}  {gateway}");
    if !reverse.is_empty() {
        line.push_str("  ");
        line.push_str(reverse);
    }
    line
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

async fn load_location(client: Arc<NaClient>, id: u32) -> Result<Detail, String> {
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
                    format!("{}  {}", status.status_name, status.container_status)
                })
                .collect(),
        ));
    }
    sections.push(match sizes {
        Ok(rows) => (
            "sizes".into(),
            rows.into_iter()
                .take(8)
                .map(|size| format!("{}  ram {}  disk {}", size.plan, size.ram, size.disk))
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
    let zone = Zone::get(&client, id).await.map_err(|err| err.to_string())?;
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
    if let Some(records) = zone.records.as_ref().filter(|rows| !rows.is_empty()) {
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
                    .map(|invoice| format!("{}  {}", invoice.id, invoice.status))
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
