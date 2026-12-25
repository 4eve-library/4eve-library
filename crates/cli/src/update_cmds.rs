//! Application update commands (ADR-0013): `4eve dist` for publishers, `4eve update` for
//! installations.

use crate::common::{Out, root_or_cwd};
use crate::{DistCmd, ExpiryArgs, UpdateArgs, UpdateCmd};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_storage::Workspace;
use four_eve_update as up;
use std::path::{Path, PathBuf};

fn expiry(text: Option<&str>, default_days: i64) -> Result<jiff::Timestamp> {
    match text {
        Some(t) => up::parse_time(t),
        None => up::days_from_now(default_days),
    }
}

fn expiries(args: &ExpiryArgs) -> Result<up::Expiries> {
    Ok(up::Expiries {
        targets: expiry(args.targets_expires.as_deref(), 180)?,
        snapshot: expiry(args.snapshot_expires.as_deref(), 90)?,
        timestamp: expiry(args.timestamp_expires.as_deref(), 30)?,
    })
}

fn root_text(s: &up::RootStatus) -> String {
    let mut text = format!(
        "Root metadata version {}{} ({}): {} of {} signatures by its root keys",
        s.version,
        if s.draft { " (rotation draft, not yet visible to clients)" } else { "" },
        s.path,
        s.signatures,
        s.threshold
    );
    if let Some(p) = &s.previous {
        text.push_str(&format!("; {} of {} by the root keys of version {}", p.signatures, p.threshold, p.version));
    }
    text.push_str(&format!("; expires {}\n", s.expires));
    for role in &s.roles {
        text.push_str(&format!("  {:<9} {} of {} key(s): {}\n", role.role, role.threshold, role.key_ids.len(), role.key_ids.join(", ")));
    }
    text.push_str(&s.next_step);
    text
}

fn signing_text(s: &up::Signing) -> String {
    let mut text = format!(
        "Metadata versions: targets {}, snapshot {}, timestamp {} (timestamp expires {}; refresh before {}).",
        s.targets_version, s.snapshot_version, s.timestamp_version, s.timestamp_expires, s.valid_until
    );
    if s.verified_under_root < s.root_version {
        text.push_str(&format!(
            "\nThe previous metadata verified under root version {} and are now signed with the keys of root version {}.",
            s.verified_under_root, s.root_version
        ));
    }
    text
}

fn publish_text(s: &up::PublishSummary) -> String {
    format!(
        "Signed {} ({} {}/{}; {} bytes; sha256 {}){}{}\n{}\nCopy the whole repository directory to mirrors or removable media.",
        s.target,
        s.info.version,
        s.info.channel,
        s.info.platform,
        s.length,
        s.sha256,
        if s.info.recommended { "; recommended" } else { "" },
        if s.info.recommended && s.info.rollout_percent < 100 { format!(" for {}% of installations", s.info.rollout_percent) } else { String::new() },
        signing_text(&s.signing)
    )
}

pub fn dist(cmd: &DistCmd, out: &Out) -> Result<u8> {
    match cmd {
        DistCmd::Keygen { output } => {
            let k = up::keygen(output)?;
            out.emit(&k, || {
                format!(
                    "Created update key {}\n  secret: {} (keep offline; never share)\n  public: {} (share with whoever builds root metadata)",
                    k.key_id, k.secret_key, k.public_key
                )
            });
        }
        DistCmd::Init { repo, root_keys, root_threshold, targets_keys, snapshot_keys, timestamp_keys, root_expires } => {
            let status = up::init(&up::InitOptions {
                repo,
                root_keys,
                root_threshold: *root_threshold,
                targets_keys,
                snapshot_keys,
                timestamp_keys,
                root_expires: expiry(root_expires.as_deref(), 365)?,
            })?;
            out.emit(&status, || root_text(&status));
        }
        DistCmd::SignRoot { repo, key } => {
            let status = up::sign_root(repo, key)?;
            out.emit(&status, || root_text(&status));
        }
        DistCmd::Rotate { repo, root_keys, root_threshold, targets_keys, snapshot_keys, timestamp_keys, root_expires } => {
            let status = up::rotate(&up::RotateOptions {
                repo,
                root_keys,
                root_threshold: *root_threshold,
                targets_keys,
                snapshot_keys,
                timestamp_keys,
                root_expires: expiry(root_expires.as_deref(), 365)?,
            })?;
            out.emit(&status, || root_text(&status));
        }
        DistCmd::Publish { repo, artifact, version, channel, platform, rollout_percent, recommend, keys, expiry } => {
            let s = up::publish(&up::PublishOptions {
                repo,
                artifact,
                version,
                channel,
                platform,
                rollout_percent: *rollout_percent,
                recommend: *recommend,
                keys,
                expiries: expiries(expiry)?,
            })?;
            out.emit(&s, || publish_text(&s));
        }
        DistCmd::Promote { repo, version, channel, platform, rollout_percent, keys, expiry } => {
            let s = up::promote(repo, version, channel, platform, *rollout_percent, keys, &expiries(expiry)?)?;
            out.emit(&s, || publish_text(&s));
        }
        DistCmd::Retract { repo, version, channel, platform, keys, expiry } => {
            let s = up::retract(repo, version, channel, platform, keys, &expiries(expiry)?)?;
            out.emit(&s, || {
                format!(
                    "Retracted {} {}/{} ({}){}; installations can no longer fetch it.\n{}",
                    s.version,
                    s.channel,
                    s.platform,
                    s.target,
                    if s.file_removed { " and deleted its file" } else { "" },
                    signing_text(&s.signing)
                )
            });
        }
        DistCmd::Refresh { repo, keys, expiry } => {
            let s = up::refresh(repo, keys, &expiries(expiry)?)?;
            out.emit(&s, || {
                let what = if s.scope == "all" { "Re-signed targets, snapshot and timestamp metadata" } else { "Renewed the timestamp" };
                format!("{what} of {}.\n{}", s.repository, signing_text(&s.signing))
            });
        }
        DistCmd::Status { repo } => {
            let s = up::status(repo)?;
            out.emit(&s, || {
                let mut text = root_text(&s.root);
                if let Some(d) = &s.draft {
                    text.push('\n');
                    text.push_str(&root_text(d));
                }
                match &s.published {
                    Some(p) => {
                        text.push_str(&format!(
                            "\nPublished metadata: targets {} (expires {}), snapshot {} (expires {}), timestamp {} (expires {}); refresh before {}.",
                            p.targets_version, p.targets_expires, p.snapshot_version, p.snapshot_expires, p.timestamp_version, p.timestamp_expires, p.valid_until
                        ));
                        if p.verified_under_root < s.root.version {
                            text.push_str(&format!(
                                "\nThey are signed under root version {}: re-sign every role with the new keys (`4eve dist refresh` with the targets, snapshot and timestamp keys).",
                                p.verified_under_root
                            ));
                        }
                    }
                    None => text.push_str("\nNothing is published yet."),
                }
                for o in &s.targets {
                    text.push_str(&format!(
                        "\n  {} {}/{} {}{} ({} bytes)",
                        o.version,
                        o.channel,
                        o.platform,
                        o.target,
                        if o.recommended { format!(" [recommended, {}%]", o.rollout_percent) } else { String::new() },
                        o.length
                    ));
                }
                text
            });
        }
    }
    Ok(exit::OK)
}

fn state_dir(root: Option<&Path>, args: &UpdateArgs) -> Result<PathBuf> {
    if let Some(s) = &args.state {
        return Ok(s.clone());
    }
    let root = root_or_cwd(root);
    if Workspace::is_workspace(&root) {
        return Ok(root.join("state").join("updates"));
    }
    Err(Error::new(Code::Usage, "give --state <dir> (update state is kept in <workspace>/state/updates when --root names a workspace)"))
}

pub fn update(root: Option<&Path>, cmd: &UpdateCmd, out: &Out) -> Result<u8> {
    let args = match cmd {
        UpdateCmd::Check(a) => a,
        UpdateCmd::Fetch { args, .. } => args,
    };
    let state = state_dir(root, args)?;
    let platform = args.platform.clone().unwrap_or_else(up::current_platform);
    let installed = args.installed.clone().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
    let opts = up::ClientOptions {
        repo: &args.repo,
        allow_http: args.allow_http,
        trusted_root: &args.trusted_root,
        state: &state,
        channel: &args.channel,
        platform: &platform,
        installed: &installed,
        allow_expired: args.allow_expired,
    };
    if args.allow_expired {
        out.progress("WARNING: metadata expiry is not enforced (--allow-expired); a frozen or stale repository cannot be detected.");
    }
    match cmd {
        UpdateCmd::Check(_) => {
            let s = up::check(&opts)?;
            out.emit(&s, || {
                let mut text = format!(
                    "Verified update repository {} (root {}, targets {}, timestamp {} expiring {}).\n{}/{}: installed {}; {}.",
                    s.repository,
                    s.root_version,
                    s.targets_version,
                    s.timestamp_version,
                    s.timestamp_expires,
                    s.channel,
                    s.platform,
                    s.installed,
                    s.explanation
                );
                for o in &s.available {
                    text.push_str(&format!(
                        "\n  {}{} ({} bytes, sha256 {})",
                        o.version,
                        if o.recommended {
                            format!(" [recommended, {}%{}]", o.rollout_percent, if o.in_rollout == Some(true) { ", includes this installation" } else { "" })
                        } else {
                            String::new()
                        },
                        o.length,
                        o.sha256
                    ));
                }
                text
            });
        }
        UpdateCmd::Fetch { output, version, allow_downgrade, .. } => {
            let s = up::fetch(&opts, version.as_deref(), output, *allow_downgrade)?;
            out.emit(&s, || {
                format!(
                    "Verified {} ({} bytes, sha256 {}) and wrote {}{}.\n{}",
                    s.version,
                    s.length,
                    s.sha256,
                    s.output,
                    if s.sanctioned_rollback { " (a rollback the signed metadata recommends)" } else { "" },
                    s.next_step
                )
            });
        }
    }
    Ok(exit::OK)
}
