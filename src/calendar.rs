use std::sync::Mutex;
use std::time::Duration;

use base64::Engine;
use chrono::{DateTime, Days, NaiveDate, Utc};
use quick_xml::events::Event;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::model::{parse_marker, EventSpec};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteEvent {
    pub uid: Option<String>,
    pub summary: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub start: NaiveDate,
    pub end: NaiveDate,
}

impl RemoteEvent {
    pub fn marker(&self) -> Option<String> {
        self.description.as_deref().and_then(parse_marker)
    }
}

pub trait CalendarClient {
    fn list_events(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<RemoteEvent>>;
    fn create_event(&self, spec: &EventSpec) -> Result<()>;
    fn update_event(&self, uid: &str, spec: &EventSpec) -> Result<()>;
    fn delete_event(&self, uid: &str) -> Result<()>;
}

const PRINCIPAL_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop><d:current-user-principal/></d:prop>
</d:propfind>"#;

const HOME_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop><c:calendar-home-set/></d:prop>
</d:propfind>"#;

const CALENDARS_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:displayname/>
    <d:resourcetype/>
  </d:prop>
</d:propfind>"#;

const REPORT_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop>
    <d:getetag/>
    <c:calendar-data/>
  </d:prop>
  <c:filter>
    <c:comp-filter name="VCALENDAR">
      <c:comp-filter name="VEVENT"/>
    </c:comp-filter>
  </c:filter>
</c:calendar-query>"#;

/// Direct CalDAV client used for iCloud, because Home Assistant's CalDAV
/// integration only supports event creation (no update or delete).
pub struct CalDavCalendar {
    base_url: String,
    username: String,
    password: String,
    calendar_name: String,
    agent: ureq::Agent,
    collection_url: Mutex<Option<String>>,
}

struct HttpResponse {
    status: u16,
    body: String,
}

impl CalDavCalendar {
    pub fn from_config(config: &Config) -> std::result::Result<Self, String> {
        let username = config.caldav_username.clone().ok_or_else(|| {
            "CalDAV username is not configured (set caldav_username in config.toml)".to_string()
        })?;
        let base_url = config.caldav_url.clone().ok_or_else(|| {
            "CalDAV URL is not configured (set caldav_url in config.toml)".to_string()
        })?;
        let base_url = format!("{}/", base_url.trim_end_matches('/'));
        let password = config
            .read_caldav_password()
            .map_err(|err| err.to_string())?
            .ok_or_else(|| {
                format!(
                    "CalDAV password file is missing or empty: {}",
                    config.caldav_password_path.display()
                )
            })?;
        let agent = build_agent(Duration::from_secs(15));
        Ok(CalDavCalendar {
            base_url,
            username,
            password,
            calendar_name: config.caldav_calendar_name.clone(),
            agent,
            collection_url: Mutex::new(None),
        })
    }

    fn auth_header(&self) -> String {
        let encoded = base64::engine::general_purpose::STANDARD
            .encode(format!("{}:{}", self.username, self.password));
        format!("Basic {encoded}")
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Result<HttpResponse> {
        let http_method = ureq::http::Method::from_bytes(method.as_bytes())
            .map_err(|err| Error::Calendar(format!("invalid HTTP method {method}: {err}")))?;
        let mut builder = ureq::http::Request::builder()
            .method(http_method)
            .uri(url)
            .header("Authorization", self.auth_header())
            .header(
                "User-Agent",
                concat!("ai-inbox/", env!("CARGO_PKG_VERSION")),
            );
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let request = builder
            .body(body.unwrap_or(""))
            .map_err(|err| Error::Calendar(format!("cannot build request: {err}")))?;
        let mut response = self
            .agent
            .run(request)
            .map_err(|err| Error::Http(format!("{method} request failed: {err}")))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|err| Error::Http(format!("reading response: {err}")))?;
        Ok(HttpResponse { status, body: text })
    }

    fn check_success(response: &HttpResponse, action: &str) -> Result<()> {
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(Error::Http(format!(
                "{action} failed: HTTP {} {}",
                response.status,
                truncate(&response.body, 300)
            )))
        }
    }

    fn propfind(&self, url: &str, depth: &str, body: &str) -> Result<String> {
        let response = self.request(
            "PROPFIND",
            url,
            &[
                ("Depth", depth),
                ("Content-Type", "application/xml; charset=utf-8"),
            ],
            Some(body),
        )?;
        if !(200..300).contains(&response.status) {
            return Err(Error::Http(format!(
                "PROPFIND failed: HTTP {} {}",
                response.status,
                truncate(&response.body, 300)
            )));
        }
        Ok(response.body)
    }

    fn collection_url(&self) -> Result<String> {
        if let Some(url) = self
            .collection_url
            .lock()
            .map_err(|_| Error::Calendar("collection cache is poisoned".into()))?
            .clone()
        {
            return Ok(url);
        }
        let url = self.discover_collection()?;
        *self
            .collection_url
            .lock()
            .map_err(|_| Error::Calendar("collection cache is poisoned".into()))? =
            Some(url.clone());
        Ok(url)
    }

    fn discover_collection(&self) -> Result<String> {
        let principal_xml = self.propfind(&self.base_url, "0", PRINCIPAL_XML)?;
        let principal_href = extract_href_under(&principal_xml, "current-user-principal")?;
        let principal_url = join_url(&self.base_url, &principal_href)?;

        let home_xml = self.propfind(&principal_url, "0", HOME_XML)?;
        let home_href = extract_href_under(&home_xml, "calendar-home-set")?;
        let home_url = join_url(&principal_url, &home_href)?;

        let calendars_xml = self.propfind(&home_url, "1", CALENDARS_XML)?;
        let calendars = parse_calendar_list(&calendars_xml)?;
        let matching = calendars
            .iter()
            .find(|(_, name)| name.trim() == self.calendar_name)
            .or_else(|| {
                calendars
                    .iter()
                    .find(|(_, name)| name.trim().eq_ignore_ascii_case(&self.calendar_name))
            });
        let Some((href, _)) = matching else {
            let available: Vec<String> = calendars
                .iter()
                .map(|(_, name)| name.clone())
                .filter(|name| !name.trim().is_empty())
                .collect();
            return Err(Error::Calendar(format!(
                "CalDAV calendar {:?} not found; available calendars: {}",
                self.calendar_name,
                available.join(", ")
            )));
        };
        let mut url = join_url(&home_url, href.trim())?;
        if !url.ends_with('/') {
            url.push('/');
        }
        Ok(url)
    }

    fn report_objects(&self) -> Result<Vec<CalDavObject>> {
        let collection_url = self.collection_url()?;
        let response = self.request(
            "REPORT",
            &collection_url,
            &[
                ("Depth", "1"),
                ("Content-Type", "application/xml; charset=utf-8"),
            ],
            Some(REPORT_XML),
        )?;
        if !(200..300).contains(&response.status) {
            return Err(Error::Http(format!(
                "REPORT failed: HTTP {} {}",
                response.status,
                truncate(&response.body, 300)
            )));
        }
        let resources = parse_multistatus_resources(&response.body)?;
        let mut objects = Vec::new();
        for (href, ics) in resources {
            let resolved = join_url(&collection_url, href.trim())?;
            if let Some(object) = parse_ics_object(&ics, &resolved) {
                objects.push(object);
            }
        }
        Ok(objects)
    }

    fn find_object_by_uid(&self, uid: &str) -> Result<Option<CalDavObject>> {
        Ok(self
            .report_objects()?
            .into_iter()
            .find(|object| object.uid.as_deref() == Some(uid)))
    }
}

impl CalendarClient for CalDavCalendar {
    fn list_events(&self, start: NaiveDate, end: NaiveDate) -> Result<Vec<RemoteEvent>> {
        let objects = self.report_objects()?;
        let events = objects
            .into_iter()
            .filter(|object| object.start <= end && object.end >= start)
            .map(|object| RemoteEvent {
                uid: object.uid,
                summary: object.summary,
                description: object.description,
                location: object.location,
                start: object.start,
                end: object.end,
            })
            .collect();
        Ok(events)
    }

    fn create_event(&self, spec: &EventSpec) -> Result<()> {
        let collection_url = self.collection_url()?;
        let uid = Uuid::new_v4().to_string();
        let ics = render_ics(&uid, spec, Utc::now());
        let resource_url = join_resource(&collection_url, &format!("{uid}.ics"))?;
        let response = self.request(
            "PUT",
            &resource_url,
            &[("Content-Type", "text/calendar; charset=utf-8")],
            Some(&ics),
        )?;
        Self::check_success(&response, "PUT event")
    }

    fn update_event(&self, uid: &str, spec: &EventSpec) -> Result<()> {
        let object = self.find_object_by_uid(uid)?.ok_or_else(|| {
            Error::Calendar(format!("calendar event with uid {uid} was not found"))
        })?;
        let ics = render_ics(uid, spec, Utc::now());
        let response = self.request(
            "PUT",
            &object.href,
            &[("Content-Type", "text/calendar; charset=utf-8")],
            Some(&ics),
        )?;
        Self::check_success(&response, "PUT updated event")
    }

    fn delete_event(&self, uid: &str) -> Result<()> {
        let Some(object) = self.find_object_by_uid(uid)? else {
            return Ok(());
        };
        let response = self.request("DELETE", &object.href, &[], None)?;
        if response.status == 404 {
            return Ok(());
        }
        Self::check_success(&response, "DELETE event")
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CalDavProbe {
    pub url: String,
    pub configured: bool,
    pub reachable: bool,
    pub calendar_name: String,
    pub calendar_found: bool,
    pub error: Option<String>,
}

/// Read-only CalDAV connectivity, authentication, and calendar discovery check.
pub fn probe_caldav(config: &Config) -> CalDavProbe {
    let any_config = config.caldav_username.is_some() || config.caldav_url.is_some();
    if !any_config {
        return CalDavProbe {
            url: String::new(),
            configured: false,
            reachable: false,
            calendar_name: config.caldav_calendar_name.clone(),
            calendar_found: false,
            error: None,
        };
    }
    let url = config.caldav_url.clone().unwrap_or_default();
    match CalDavCalendar::from_config(config) {
        Err(err) => CalDavProbe {
            url,
            configured: false,
            reachable: false,
            calendar_name: config.caldav_calendar_name.clone(),
            calendar_found: false,
            error: Some(err),
        },
        Ok(client) => match client.collection_url() {
            Ok(_) => CalDavProbe {
                url,
                configured: true,
                reachable: true,
                calendar_name: config.caldav_calendar_name.clone(),
                calendar_found: true,
                error: None,
            },
            Err(err) => CalDavProbe {
                url,
                configured: true,
                reachable: false,
                calendar_name: config.caldav_calendar_name.clone(),
                calendar_found: false,
                error: Some(err.to_string()),
            },
        },
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HaProbe {
    pub url: String,
    pub configured: bool,
    pub reachable: bool,
    pub calendar_entity: String,
    pub calendar_found: bool,
    pub error: Option<String>,
}

/// Optional Home Assistant connectivity/entity check for `doctor`.
pub fn probe_ha(config: &Config) -> HaProbe {
    let Some(url) = config.ha_url.clone() else {
        return HaProbe {
            url: String::new(),
            configured: false,
            reachable: false,
            calendar_entity: config.calendar_entity.clone(),
            calendar_found: false,
            error: None,
        };
    };
    let token = match config.read_token() {
        Ok(Some(token)) => token,
        Ok(None) => {
            return HaProbe {
                url,
                configured: false,
                reachable: false,
                calendar_entity: config.calendar_entity.clone(),
                calendar_found: false,
                error: Some(format!(
                    "token file is missing or empty: {}",
                    config.token_path.display()
                )),
            };
        }
        Err(err) => {
            return HaProbe {
                url,
                configured: true,
                reachable: false,
                calendar_entity: config.calendar_entity.clone(),
                calendar_found: false,
                error: Some(err.to_string()),
            };
        }
    };

    let agent = build_agent(Duration::from_secs(5));
    let url = format!(
        "{}/api/states/{}",
        url.trim_end_matches('/'),
        config.calendar_entity
    );
    match agent
        .get(&url)
        .header("Authorization", &format!("Bearer {token}"))
        .header("Accept", "application/json")
        .call()
    {
        Ok(mut response) => {
            let status = response.status();
            let body = response.body_mut().read_to_string().unwrap_or_default();
            if status.is_success() {
                HaProbe {
                    url,
                    configured: true,
                    reachable: true,
                    calendar_entity: config.calendar_entity.clone(),
                    calendar_found: true,
                    error: None,
                }
            } else if status.as_u16() == 401 {
                HaProbe {
                    url,
                    configured: false,
                    reachable: false,
                    calendar_entity: config.calendar_entity.clone(),
                    calendar_found: false,
                    error: Some("Home Assistant authentication failed (HTTP 401)".into()),
                }
            } else {
                let _ = body;
                HaProbe {
                    url,
                    configured: true,
                    reachable: true,
                    calendar_entity: config.calendar_entity.clone(),
                    calendar_found: false,
                    error: Some(format!("calendar entity check returned HTTP {status}")),
                }
            }
        }
        Err(err) => HaProbe {
            url,
            configured: true,
            reachable: false,
            calendar_entity: config.calendar_entity.clone(),
            calendar_found: false,
            error: Some(format!("Home Assistant request failed: {err}")),
        },
    }
}

#[derive(Debug, Clone)]
struct CalDavObject {
    href: String,
    uid: Option<String>,
    summary: String,
    description: Option<String>,
    location: Option<String>,
    start: NaiveDate,
    end: NaiveDate,
}

fn build_agent(timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .allow_non_standard_methods(true)
        .tls_config(tls)
        .build();
    ureq::Agent::new_with_config(config)
}

fn truncate(text: &str, max: usize) -> String {
    let cleaned: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= max {
        cleaned
    } else {
        let prefix: String = cleaned.chars().take(max).collect();
        format!("{prefix}…")
    }
}

fn join_url(base: &str, href: &str) -> Result<String> {
    let base = url::Url::parse(base)
        .map_err(|err| Error::Calendar(format!("invalid CalDAV URL {base:?}: {err}")))?;
    base.join(href)
        .map(|url| url.to_string())
        .map_err(|err| Error::Calendar(format!("cannot resolve CalDAV href {href:?}: {err}")))
}

fn join_resource(collection_url: &str, name: &str) -> Result<String> {
    let base = url::Url::parse(collection_url)
        .map_err(|err| Error::Calendar(format!("invalid CalDAV collection URL: {err}")))?;
    base.join(name)
        .map(|url| url.to_string())
        .map_err(|err| Error::Calendar(format!("cannot build CalDAV resource URL: {err}")))
}

fn local_name_bytes(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    text.rsplit(':').next().unwrap_or(&text).to_string()
}

fn resolve_xml_ref(name: &str) -> String {
    match name {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        _ if name.starts_with("#x") || name.starts_with("#X") => {
            u32::from_str_radix(&name[2..], 16)
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_else(|| format!("&{name};"))
        }
        _ if name.starts_with('#') => name[1..]
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_else(|| format!("&{name};")),
        _ => format!("&{name};"),
    }
}

fn append_xml_text(target: &mut String, event: &Event<'_>) -> Result<bool> {
    match event {
        Event::Text(text) => {
            let decoded = text
                .decode()
                .map_err(|err| Error::Parse(format!("XML decode error: {err}")))?;
            let unescaped = quick_xml::escape::unescape(&decoded)
                .map_err(|err| Error::Parse(format!("XML entity error: {err}")))?;
            target.push_str(&unescaped);
            Ok(true)
        }
        Event::CData(data) => {
            let decoded = data
                .decode()
                .map_err(|err| Error::Parse(format!("XML decode error: {err}")))?;
            target.push_str(&decoded);
            Ok(true)
        }
        Event::GeneralRef(reference) => {
            let name = reference
                .decode()
                .map_err(|err| Error::Parse(format!("XML reference decode error: {err}")))?;
            target.push_str(&resolve_xml_ref(&name));
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn extract_href_under(xml: &str, container: &str) -> Result<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut stack: Vec<String> = Vec::new();
    let mut in_container = false;
    let mut capture_href = false;
    let mut href = String::new();
    loop {
        let event = reader
            .read_event()
            .map_err(|err| Error::Parse(format!("XML parse error: {err}")))?;
        match &event {
            Event::Start(element) => {
                let name = local_name_bytes(element.name().as_ref());
                stack.push(name.clone());
                if name == container {
                    in_container = true;
                } else if in_container && name == "href" {
                    capture_href = true;
                    href.clear();
                }
            }
            Event::End(element) => {
                let name = local_name_bytes(element.name().as_ref());
                if capture_href && name == "href" {
                    let value = href.trim().to_string();
                    if !value.is_empty() {
                        return Ok(value);
                    }
                    capture_href = false;
                }
                if name == container {
                    in_container = false;
                }
                stack.pop();
            }
            Event::Eof => break,
            other => {
                if capture_href {
                    append_xml_text(&mut href, other)?;
                }
            }
        }
    }
    Err(Error::Calendar(format!(
        "CalDAV response has no {container} href"
    )))
}

fn parse_calendar_list(xml: &str) -> Result<Vec<(String, String)>> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut responses = Vec::new();
    let mut in_response = false;
    let mut href = String::new();
    let mut displayname = String::new();
    let mut capture_href = false;
    let mut capture_display = false;
    loop {
        let event = reader
            .read_event()
            .map_err(|err| Error::Parse(format!("XML parse error: {err}")))?;
        match &event {
            Event::Start(element) => {
                let name = local_name_bytes(element.name().as_ref());
                if name == "response" {
                    in_response = true;
                    href.clear();
                    displayname.clear();
                    capture_href = false;
                    capture_display = false;
                } else if in_response {
                    if name == "href" && href.is_empty() {
                        capture_href = true;
                    } else if name == "displayname" {
                        capture_display = true;
                        displayname.clear();
                    }
                }
            }
            Event::End(element) => {
                let name = local_name_bytes(element.name().as_ref());
                if name == "href" {
                    capture_href = false;
                } else if name == "displayname" {
                    capture_display = false;
                } else if name == "response" && in_response {
                    responses.push((href.trim().to_string(), displayname.trim().to_string()));
                    in_response = false;
                }
            }
            Event::Eof => break,
            other => {
                if capture_href {
                    append_xml_text(&mut href, other)?;
                }
                if capture_display {
                    append_xml_text(&mut displayname, other)?;
                }
            }
        }
    }
    Ok(responses)
}

fn parse_multistatus_resources(xml: &str) -> Result<Vec<(String, String)>> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut resources = Vec::new();
    let mut in_response = false;
    let mut href = String::new();
    let mut calendar_data = String::new();
    let mut capture_href = false;
    let mut capture_data = false;
    loop {
        let event = reader
            .read_event()
            .map_err(|err| Error::Parse(format!("XML parse error: {err}")))?;
        match &event {
            Event::Start(element) => {
                let name = local_name_bytes(element.name().as_ref());
                if name == "response" {
                    in_response = true;
                    href.clear();
                    calendar_data.clear();
                    capture_href = false;
                    capture_data = false;
                } else if in_response {
                    if name == "href" && href.is_empty() {
                        capture_href = true;
                    } else if name == "calendar-data" {
                        capture_data = true;
                        calendar_data.clear();
                    }
                }
            }
            Event::End(element) => {
                let name = local_name_bytes(element.name().as_ref());
                if name == "href" {
                    capture_href = false;
                } else if name == "calendar-data" {
                    capture_data = false;
                } else if name == "response" && in_response {
                    if !href.trim().is_empty() && !calendar_data.is_empty() {
                        resources.push((href.trim().to_string(), calendar_data.clone()));
                    }
                    in_response = false;
                }
            }
            Event::Eof => break,
            other => {
                if capture_href {
                    append_xml_text(&mut href, other)?;
                }
                if capture_data {
                    append_xml_text(&mut calendar_data, other)?;
                }
            }
        }
    }
    Ok(resources)
}

fn parse_ics_date(value: &str) -> Option<NaiveDate> {
    let value = value.trim();
    if let Ok(date) = NaiveDate::parse_from_str(value, "%Y%m%d") {
        return Some(date);
    }
    if let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return Some(date);
    }
    if value.len() >= 8 && value[..8].chars().all(|c| c.is_ascii_digit()) {
        return NaiveDate::parse_from_str(&value[..8], "%Y%m%d").ok();
    }
    None
}

fn unescape_ics_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') | Some('N') => out.push('\n'),
            Some(',') => out.push(','),
            Some(';') => out.push(';'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn escape_ics_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

fn unfold_ics_lines(ics: &str) -> Vec<String> {
    let normalized = ics.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for raw in normalized.split('\n') {
        if let Some(rest) = raw.strip_prefix(' ').or_else(|| raw.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
            }
        } else if !raw.is_empty() {
            lines.push(raw.to_string());
        }
    }
    lines
}

fn parse_ics_object(ics: &str, href: &str) -> Option<CalDavObject> {
    let lines = unfold_ics_lines(ics);
    let mut in_event = false;
    let mut uid = None;
    let mut summary = String::new();
    let mut description = None;
    let mut location = None;
    let mut start = None;
    let mut end = None;

    for line in lines {
        let upper = line.to_ascii_uppercase();
        if upper == "BEGIN:VEVENT" {
            in_event = true;
            continue;
        }
        if upper == "END:VEVENT" {
            break;
        }
        if !in_event {
            continue;
        }
        let Some((name_and_params, value)) = line.split_once(':') else {
            continue;
        };
        let name = name_and_params
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        match name.as_str() {
            "UID" => uid = Some(value.trim().to_string()),
            "SUMMARY" => summary = unescape_ics_text(value),
            "DESCRIPTION" => description = Some(unescape_ics_text(value)),
            "LOCATION" => location = Some(unescape_ics_text(value)),
            "DTSTART" => start = parse_ics_date(value),
            "DTEND" => end = parse_ics_date(value),
            _ => {}
        }
    }

    let start = start?;
    let end = end.unwrap_or(start + Days::new(1));
    Some(CalDavObject {
        href: href.to_string(),
        uid,
        summary,
        description,
        location,
        start,
        end,
    })
}

fn fold_ics_line(line: &str) -> String {
    if line.len() <= 75 {
        return line.to_string();
    }
    let mut result = String::new();
    let mut current = String::new();
    let mut limit = 75usize;
    for ch in line.chars() {
        if current.len() + ch.len_utf8() > limit {
            if !result.is_empty() {
                result.push_str("\r\n ");
            }
            result.push_str(&current);
            current.clear();
            limit = 74;
        }
        current.push(ch);
    }
    if !result.is_empty() {
        result.push_str("\r\n ");
    }
    result.push_str(&current);
    result
}

fn render_ics(uid: &str, spec: &EventSpec, now: DateTime<Utc>) -> String {
    let lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//ai-inbox//EN".to_string(),
        "CALSCALE:GREGORIAN".to_string(),
        "BEGIN:VEVENT".to_string(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{}", now.format("%Y%m%dT%H%M%SZ")),
        format!("DTSTART;VALUE=DATE:{}", spec.start_date.format("%Y%m%d")),
        format!("DTEND;VALUE=DATE:{}", spec.end_date.format("%Y%m%d")),
        format!("SUMMARY:{}", escape_ics_text(&spec.summary)),
        format!("DESCRIPTION:{}", escape_ics_text(&spec.description)),
        "END:VEVENT".to_string(),
        "END:VCALENDAR".to_string(),
    ];
    let folded: Vec<String> = lines.iter().map(|line| fold_ics_line(line)).collect();
    format!("{}\r\n", folded.join("\r\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse_date;

    fn spec() -> EventSpec {
        EventSpec {
            summary: "[AI][Finanzen] AGB zustimmen – Consorsbank".into(),
            description: "Quelle: Consorsbank\nQuelle-ID: consorsbank:doc:638\nAktion: AGB; zustimmen, bitte\nErstellt durch KI am 13.12.2026 – bitte prüfen".into(),
            start_date: parse_date("2026-12-16").unwrap(),
            end_date: parse_date("2026-12-17").unwrap(),
        }
    }

    #[test]
    fn ics_roundtrips_with_escaping_and_folding() {
        let spec = spec();
        let now = DateTime::parse_from_rfc3339("2026-12-16T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let ics = render_ics("uid-1", &spec, now);
        assert!(ics.contains("BEGIN:VEVENT"));
        assert!(ics.contains("\r\n "));
        assert!(ics.contains("SUMMARY:[AI][Finanzen] AGB zustimmen – Consorsbank"));
        let parsed = parse_ics_object(&ics, "https://example.test/event.ics").unwrap();
        assert_eq!(parsed.uid.as_deref(), Some("uid-1"));
        assert_eq!(parsed.summary, spec.summary);
        assert_eq!(
            parsed.description.as_deref(),
            Some(spec.description.as_str())
        );
        assert_eq!(parsed.start, spec.start_date);
        assert_eq!(parsed.end, spec.end_date);
        assert_eq!(parsed.href, "https://example.test/event.ics");
    }

    #[test]
    fn parses_calendar_list_and_hrefs() {
        let list = r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/123/calendars/</d:href>
    <d:propstat><d:prop><d:displayname>Work</d:displayname><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat>
  </d:response>
  <d:response>
    <d:href>/123/calendars/abc/</d:href>
    <d:propstat><d:prop><d:displayname>AI Inbox</d:displayname><d:resourcetype><d:collection/><c:calendar xmlns:c="urn:ietf:params:xml:ns:caldav"/></d:resourcetype></d:prop></d:propstat>
  </d:response>
</d:multistatus>"#;
        let calendars = parse_calendar_list(list).unwrap();
        assert_eq!(calendars.len(), 2);
        assert_eq!(calendars[1].0, "/123/calendars/abc/");
        assert_eq!(calendars[1].1, "AI Inbox");

        let principal = r#"<d:multistatus xmlns:d="DAV:">
          <d:response><d:href>/</d:href><d:propstat><d:prop>
          <d:current-user-principal><d:href>/123/principal/</d:href></d:current-user-principal>
          </d:prop></d:propstat></d:response></d:multistatus>"#;
        assert_eq!(
            extract_href_under(principal, "current-user-principal").unwrap(),
            "/123/principal/"
        );
    }

    #[test]
    fn parses_multistatus_report_and_entities() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:response>
    <d:href>/cal/evt.ics</d:href>
    <d:propstat>
      <d:prop>
        <d:getetag>"etag-1"</d:getetag>
        <c:calendar-data>BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
UID:abc
DTSTART;VALUE=DATE:20261216
DTEND;VALUE=DATE:20261217
SUMMARY:Test &amp; More
DESCRIPTION:Line 1\nLine 2
END:VEVENT
END:VCALENDAR
</c:calendar-data>
      </d:prop>
    </d:propstat>
  </d:response>
</d:multistatus>"#;
        let resources = parse_multistatus_resources(xml).unwrap();
        assert_eq!(resources.len(), 1);
        let object = parse_ics_object(&resources[0].1, &resources[0].0).unwrap();
        assert_eq!(object.uid.as_deref(), Some("abc"));
        assert_eq!(object.summary, "Test & More");
        assert_eq!(object.description.as_deref(), Some("Line 1\nLine 2"));
        assert_eq!(object.start, parse_date("2026-12-16").unwrap());
    }

    #[test]
    fn date_and_escape_helpers() {
        assert_eq!(
            parse_ics_date("20261216T090000Z"),
            Some(parse_date("2026-12-16").unwrap())
        );
        assert_eq!(unescape_ics_text("a\\, b\\; c\\\\ d\\n"), "a, b; c\\ d\n");
        assert_eq!(escape_ics_text("a,b;c\\d\ne"), "a\\,b\\;c\\\\d\\ne");
    }
}
