//! `4eve harvest`: save the pages of one OAI-PMH `ListRecords` request from a repository the
//! curator is authorized to harvest, with a record of how they were obtained, for `4eve convert`
//! (docs/CURATOR.md §3). Only metadata is requested and nothing a record links to is downloaded.
//! Every page is saved as received, with its digest, once it reads as an OAI-PMH response; an
//! interrupted or limited harvest continues from its last resumption token.

use crate::HarvestArgs;
use crate::common::{Out, clock_from_env};
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::fsutil::{is_occupied, write_atomic};
use four_eve_storage::adapters::{self, HARVEST_NAME, HARVEST_SCHEMA, Harvest, HarvestPage, MAX_INPUT_BYTES};
use serde_json::json;
use std::time::Duration;

/// A busy repository (HTTP 503) is asked again this many times, waiting as it says.
const RETRIES: u32 = 3;
/// A repository that asks for a longer wait is tried again later instead.
const MAX_RETRY_AFTER_SECS: u64 = 300;

/// The base URL: `https://`, or `http://` on this machine or with `allow_http`; no credentials,
/// query or fragment (the protocol's arguments are the query).
fn endpoint(raw: &str, allow_http: bool) -> Result<url::Url> {
    let url = url::Url::parse(raw.trim()).map_err(|e| Error::new(Code::Usage, format!("{raw}: not an address ({e})")))?;
    let on_this_machine = match url.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    match url.scheme() {
        "https" => {}
        "http" if on_this_machine || allow_http => {}
        "http" => {
            return Err(Error::new(
                Code::HttpNotAllowed,
                format!("{raw}: plain HTTP is refused except on this machine; use HTTPS, or --allow-http on a network you trust"),
            ));
        }
        _ => return Err(Error::new(Code::Usage, format!("{raw}: give the repository's https:// base URL"))),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::new(Code::Usage, "the base URL must not carry credentials"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(Error::new(Code::Usage, format!("{raw}: give the base URL without a query; 4eve adds verb, metadataPrefix and the other arguments")));
    }
    Ok(url)
}

/// The characters OAI-PMH allows in a metadata prefix, and in set specs with `:` between levels.
fn check_argument(name: &str, value: &str, colon: bool) -> Result<()> {
    let ok = !value.is_empty()
        && value.len() <= 200
        && value.chars().all(|c| c.is_ascii_alphanumeric() || "-_.!~*'()".contains(c) || colon && c == ':')
        && !(colon && (value.starts_with(':') || value.ends_with(':') || value.contains("::")));
    if ok { Ok(()) } else { Err(Error::new(Code::Usage, format!("--{name} {value:?} is not a valid OAI-PMH {name}"))) }
}

/// OAI-PMH dates: `YYYY-MM-DD`, or `YYYY-MM-DDThh:mm:ssZ` if the repository supports seconds.
/// Returns true for the finer granularity.
fn check_date(name: &str, value: &str) -> Result<bool> {
    let day = |d: &str| {
        let b = d.as_bytes();
        b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    };
    if day(value) {
        return Ok(false);
    }
    if value.len() == 20 && Timestamp::parse(value).is_ok() {
        return Ok(true);
    }
    Err(Error::new(Code::Usage, format!("--{name} {value:?}: use YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ")))
}

fn request_url(base: &url::Url, h: &Harvest) -> url::Url {
    let mut url = base.clone();
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("verb", "ListRecords");
        match &h.next_token {
            // The resumption token is an exclusive argument.
            Some(token) => {
                query.append_pair("resumptionToken", token);
            }
            None => {
                query.append_pair("metadataPrefix", &h.metadata_prefix);
                for (name, value) in [("set", &h.set), ("from", &h.from), ("until", &h.until)] {
                    if let Some(v) = value {
                        query.append_pair(name, v);
                    }
                }
            }
        }
    }
    url
}

/// GET one page: a busy repository (503) is asked again after the wait it requests; redirects are
/// not followed.
fn fetch(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>> {
    let unavailable = |m: String| Error::new(Code::HarvestUnavailable, m);
    for attempt in 0..=RETRIES {
        let mut response = agent.get(url).call().map_err(|e| unavailable(format!("{url}: {e}")))?;
        let status = response.status().as_u16();
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::trim).map(str::to_owned);
        match status {
            200 => {
                return response
                    .body_mut()
                    .with_config()
                    .limit(MAX_INPUT_BYTES)
                    .read_to_vec()
                    .map_err(|e| unavailable(format!("{url}: the page could not be read, or is larger than 64 MB ({e})")));
            }
            503 if attempt < RETRIES => {
                let wait = header("retry-after").and_then(|v| v.parse::<u64>().ok()).unwrap_or(10);
                if wait > MAX_RETRY_AFTER_SECS {
                    return Err(unavailable(format!("{url}: the repository asks to wait {wait} s; try again later")));
                }
                eprintln!("The repository is busy; waiting {wait} s as it asks.");
                std::thread::sleep(Duration::from_secs(wait));
            }
            300..=399 => {
                let to = header("location").unwrap_or_else(|| "another address".to_owned());
                return Err(unavailable(format!("{url}: the repository redirects to {to}; give that address if you trust it")));
            }
            _ => return Err(unavailable(format!("{url}: HTTP {status}"))),
        }
    }
    Err(unavailable(format!("{url}: the repository was still busy after {RETRIES} retries")))
}

pub fn harvest(args: &HarvestArgs, out: &Out) -> Result<u8> {
    let base = endpoint(&args.endpoint, args.allow_http)?;
    check_argument("metadata-prefix", &args.metadata_prefix, false)?;
    if let Some(set) = &args.set {
        check_argument("set", set, true)?;
    }
    let fine = [("since", &args.since), ("until", &args.until)]
        .into_iter()
        .filter_map(|(name, value)| value.as_deref().map(|v| check_date(name, v)))
        .collect::<Result<Vec<bool>>>()?;
    if fine.len() == 2 && fine[0] != fine[1] {
        return Err(Error::new(Code::Usage, "--since and --until must have the same granularity"));
    }
    if args.max_pages == 0 || !(0.0..=60.0).contains(&args.pause) {
        return Err(Error::new(Code::Usage, "--max-pages must be at least 1 and --pause between 0 and 60 seconds"));
    }
    let clock = clock_from_env()?;
    let now = || clock.now().ok_or_else(|| Error::new(Code::ClockUncertain, "a harvest records when each page was fetched; set the device time"));
    let same_request = |h: &Harvest| {
        h.endpoint == base.as_str() && h.metadata_prefix == args.metadata_prefix && h.set == args.set && h.from == args.since && h.until == args.until
    };
    let mut state = match adapters::read_harvest(&args.output)? {
        Some(h) if h.complete => {
            return Err(Error::new(Code::DestinationExists, format!("{} holds a finished harvest; harvest into a new folder", args.output.display())));
        }
        Some(h) if !same_request(&h) => {
            return Err(Error::new(
                Code::Usage,
                format!(
                    "{} holds an unfinished harvest of {} ({}); continue it with the same arguments, or harvest into a new folder",
                    args.output.display(),
                    h.endpoint,
                    h.metadata_prefix
                ),
            ));
        }
        Some(h) => h,
        None if is_occupied(&args.output) => {
            return Err(Error::new(Code::DestinationExists, format!("{} is not empty; harvest into a new folder", args.output.display())));
        }
        None => {
            let started = now()?;
            Harvest {
                schema: HARVEST_SCHEMA.to_owned(),
                endpoint: base.to_string(),
                metadata_prefix: args.metadata_prefix.clone(),
                set: args.set.clone(),
                from: args.since.clone(),
                until: args.until.clone(),
                started,
                updated: started,
                complete: false,
                next_token: None,
                pages: Vec::new(),
                records: 0,
                deleted: 0,
            }
        }
    };
    let continued = !state.pages.is_empty();
    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(120)))
        .timeout_recv_body(Some(Duration::from_secs(600)))
        .http_status_as_error(false)
        .max_redirects(0)
        .user_agent(format!("4eve/{} (OAI-PMH harvest)", env!("CARGO_PKG_VERSION")))
        .build()
        .new_agent();
    let mut fetched = 0u32;
    while !state.complete && fetched < args.max_pages {
        if fetched > 0 && args.pause > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(args.pause));
        }
        let url = request_url(&base, &state);
        let bytes = fetch(&agent, url.as_str())?;
        let page = adapters::oai_page(&bytes).map_err(|e| Error::new(Code::HarvestRefused, format!("{url}: {}", e.message)))?;
        if let Some((code, message)) = page.error.as_ref().filter(|(code, _)| code != "noRecordsMatch") {
            let hint = match code.as_str() {
                "badResumptionToken" => {
                    "; the resumption token expired or is unknown: harvest again into a new folder (with --since to take only newer changes)"
                }
                "cannotDisseminateFormat" => "; ask the repository which formats it offers (verb ListMetadataFormats) and give one with --metadata-prefix",
                _ => "",
            };
            return Err(Error::new(Code::HarvestRefused, format!("{url}: the repository answered {code}: {message}{hint}")));
        }
        if page.token.is_some() && page.token == state.next_token {
            return Err(Error::new(Code::HarvestRefused, format!("{url}: the repository answered with the same resumption token again")));
        }
        let file = format!("pages/{:06}.xml", state.pages.len() + 1);
        // A file already at this name is left by a run interrupted before it was recorded.
        write_atomic(&args.output.join(&file), &bytes)?;
        state.pages.push(HarvestPage {
            file,
            url: url.to_string(),
            fetched: now()?,
            sha256: Sha256Digest::of_bytes(&bytes).hex().to_owned(),
            bytes: bytes.len() as u64,
            records: page.records,
            deleted: page.deleted,
        });
        state.records += page.records;
        state.deleted += page.deleted;
        state.complete = page.token.is_none();
        state.next_token = page.token;
        state.updated = now()?;
        let record = serde_json::to_vec_pretty(&state).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        write_atomic(&args.output.join(HARVEST_NAME), &record)?;
        fetched += 1;
    }
    let summary = json!({
        "output": args.output.display().to_string(),
        "endpoint": state.endpoint,
        "continued": continued,
        "pages_fetched": fetched,
        "pages": state.pages.len(),
        "records": state.records,
        "deleted": state.deleted,
        "complete": state.complete,
        "next_step": if state.complete {
            format!("Convert it: 4eve convert {} --from oai-pmh --rights <template> --source-name <name> --source-terms <terms> --output <new folder>", args.output.display())
        } else {
            format!("The repository has more records; run the same command to continue into {}", args.output.display())
        },
    });
    out.emit(&summary, || {
        format!(
            "{} page(s) fetched from {} into {}: {} record(s) and {} deleted in {} page(s) so far{}.\n{}",
            fetched,
            state.endpoint,
            args.output.display(),
            state.records,
            state.deleted,
            state.pages.len(),
            if state.complete { ", complete" } else { ", unfinished" },
            summary["next_step"].as_str().unwrap_or("")
        )
    });
    Ok(if state.complete { exit::OK } else { exit::INCOMPLETE })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_this_machine_and_no_query_or_credentials() {
        assert!(endpoint("https://repository.example/oai", false).is_ok());
        for local in ["http://127.0.0.1:8080/oai", "http://localhost/oai", "http://[::1]/oai"] {
            assert!(endpoint(local, false).is_ok(), "{local}");
        }
        assert_eq!(endpoint("http://repository.example/oai", false).map_err(|e| e.code).err(), Some(Code::HttpNotAllowed));
        assert_eq!(endpoint("http://127.0.0.1.repository.example/oai", false).map_err(|e| e.code).err(), Some(Code::HttpNotAllowed));
        assert!(endpoint("http://repository.example/oai", true).is_ok(), "--allow-http");
        for refused in ["https://repository.example/oai?verb=Identify", "https://user:secret@repository.example/oai", "ftp://repository.example/oai", "oai"] {
            assert_eq!(endpoint(refused, true).map_err(|e| e.code).err(), Some(Code::Usage), "{refused}");
        }
    }

    #[test]
    fn arguments_and_dates_follow_the_protocol() {
        assert!(check_argument("set", "maps:romania", true).is_ok());
        assert!(check_argument("metadata-prefix", "marc21", false).is_ok());
        for bad in ["", "a b", "x&verb=Identify", ":maps", "maps::x"] {
            assert!(check_argument("set", bad, true).is_err(), "{bad:?}");
        }
        assert!(check_argument("metadata-prefix", "a:b", false).is_err());
        assert_eq!(check_date("since", "2026-09-01").ok(), Some(false));
        assert_eq!(check_date("since", "2026-09-01T10:00:00Z").ok(), Some(true));
        for bad in ["2026-9-1", "2026-09-01T10:00Z", "yesterday"] {
            assert!(check_date("since", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_resumption_token_is_the_only_argument_besides_the_verb() {
        let base = endpoint("https://repository.example/oai", false).expect("url");
        let mut h = Harvest {
            schema: HARVEST_SCHEMA.into(),
            endpoint: base.to_string(),
            metadata_prefix: "oai_dc".into(),
            set: Some("maps".into()),
            from: Some("2026-01-01".into()),
            until: None,
            started: Timestamp(0),
            updated: Timestamp(0),
            complete: false,
            next_token: None,
            pages: Vec::new(),
            records: 0,
            deleted: 0,
        };
        assert_eq!(request_url(&base, &h).as_str(), "https://repository.example/oai?verb=ListRecords&metadataPrefix=oai_dc&set=maps&from=2026-01-01");
        h.next_token = Some("a b/c+d=&e".into());
        assert_eq!(request_url(&base, &h).as_str(), "https://repository.example/oai?verb=ListRecords&resumptionToken=a+b%2Fc%2Bd%3D%26e");
    }
}
