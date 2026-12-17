//! Unicode Windows network discovery; filesystem handoff requires explicit activation.
use crate::{
    adapter::{Adapter, Context, NodeKind, Record, Target},
    api::{ActivationTarget, Address, AddressEncoding, ErrorCode, Failure},
};
#[allow(unsafe_code)]
mod mpr;
mod path;
mod resource;
pub struct Windows;

/// A listing: the network provider's, or, where the provider reports that no computer
/// browser answers (current Windows no longer runs one), the computers that network
/// discovery found (`crate::wsd`), as Explorer's Network folder finds them.
pub enum Cursor {
    Native { cursor: mpr::Cursor, listed: bool },
    Discovered(std::vec::IntoIter<Record>),
}
impl std::fmt::Debug for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Native { .. } => "WindowsNetworkCursor",
            Self::Discovered(_) => "WindowsDiscoveredCursor",
        })
    }
}

/// Whether `target` is the Microsoft Windows Network provider itself. Its listing needs the
/// SMB 1 computer browser, which current Windows no longer runs: the provider then blocks
/// for about ten seconds before it reports extended error 6118, so network discovery lists
/// its computers instead, without asking it.
fn windows_network(target: &Target) -> bool {
    use windows_sys::Win32::NetworkManagement::WNet::RESOURCEDISPLAYTYPE_NETWORK;
    target.kind == NodeKind::Container
        && resource::Resource::decode(&target.key).is_ok_and(|resource| {
            resource.display_type == RESOURCEDISPLAYTYPE_NETWORK
                // A provider node names itself as its remote name, or has none.
                && resource.remote.as_ref().is_none_or(|remote| {
                    remote.is_empty() || Some(remote) == resource.provider.as_ref()
                })
                && resource.provider.as_deref().is_some()
                && resource.provider.as_deref() == mpr::lanman_provider()
        })
}

/// The computers that network discovery finds, as servers like a typed `\\name`;
/// `denied`, the provider's own failure where it was asked. The provider reports 6118
/// only after it has blocked for about ten seconds, the request's whole budget, so the
/// discovery that replaces its listing gets a budget of its own.
fn discovered(context: &Context<'_>, denied: Option<&Failure>) -> Result<Cursor, Failure> {
    if denied.is_some() {
        context.renew(crate::wsd::BUDGET);
    }
    // This computer is listed too, as Explorer lists it; no probe of its own reaches it.
    let local = std::env::var("COMPUTERNAME").ok();
    let names = crate::wsd::discover(context, local.as_deref())?;
    let records: Vec<Record> = names
        .iter()
        .filter_map(|name| Windows::manual(&format!("\\\\{name}")).ok())
        .collect();
    if records.is_empty() {
        return Err(Failure {
            code: ErrorCode::Unavailable,
            os_code: denied.and_then(|denied| denied.os_code),
            message: "Windows no longer lists the computers of a workgroup (error 6118), and \
                      no computer answered network discovery. Network discovery may be \
                      turned off for this network; open a computer by typing \\\\name."
                .into(),
        });
    }
    Ok(Cursor::Discovered(records.into_iter()))
}

impl Adapter for Windows {
    type Cursor = Cursor;
    fn root() -> Record {
        Record {
            target: Target {
                kind: NodeKind::Root,
                key: b"WNET-ROOT\x01".to_vec(),
            },
            display: "Network".into(),
        }
    }
    fn validate(target: &Target) -> Result<(), Failure> {
        if target.kind == NodeKind::Root {
            return if *target == Self::root().target {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        let resource = resource::Resource::decode(&target.key)?;
        if resource.classify()? == Some(target.kind) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
    fn manual(input: &str) -> Result<Record, Failure> {
        use windows_sys::Win32::NetworkManagement::WNet::*;
        let (remote, kind) = path::manual(input)?;
        let resource = resource::Resource {
            scope: RESOURCE_GLOBALNET,
            kind: RESOURCETYPE_DISK,
            display_type: if kind == NodeKind::Server {
                resource::DISPLAY_SERVER
            } else {
                resource::DISPLAY_SHARE
            },
            usage: if kind == NodeKind::Server {
                RESOURCEUSAGE_CONTAINER
            } else {
                RESOURCEUSAGE_CONNECTABLE
            },
            remote: Some(remote),
            ..Default::default()
        };
        resource.record()?.ok_or_else(unsupported)
    }
    fn begin(target: &Target, context: &Context<'_>) -> Result<Self::Cursor, Failure> {
        if windows_network(target) {
            context.check()?;
            Self::validate(target)?;
            return discovered(context, None);
        }
        match mpr::begin(target, context) {
            Ok(cursor) => Ok(Cursor::Native {
                cursor,
                listed: false,
            }),
            Err(error) if mpr::no_browser(&error) => discovered(context, Some(&error)),
            Err(error) => Err(error),
        }
    }
    fn next(cursor: &mut Self::Cursor, context: &Context<'_>) -> Result<Option<Record>, Failure> {
        let denied = match cursor {
            Cursor::Native { cursor, listed } => match cursor.next(context) {
                // Only a listing that listed nothing yet is replaced.
                Err(error) if !*listed && mpr::no_browser(&error) => error,
                result => {
                    *listed |= matches!(result, Ok(Some(_)));
                    return result;
                }
            },
            Cursor::Discovered(records) => {
                context.check()?;
                return Ok(records.next());
            }
        };
        *cursor = discovered(context, Some(&denied))?;
        Self::next(cursor, context)
    }
    fn activate(target: &Target, context: &Context<'_>) -> Result<ActivationTarget, Failure> {
        context.check()?;
        Self::validate(target)?;
        let result = if target.kind == NodeKind::Share {
            let resource = resource::Resource::decode(&target.key)?;
            ActivationTarget::Native(Address {
                encoding: AddressEncoding::WindowsUtf16Le,
                bytes: path::native(resource.remote.as_deref().ok_or_else(invalid)?)?,
            })
        } else {
            ActivationTarget::WithinProvider(Address {
                encoding: AddressEncoding::Opaque,
                bytes: target.key.clone(),
            })
        };
        context.check()?;
        Ok(result)
    }
}
fn unsupported() -> Failure {
    Failure::new(ErrorCode::Unsupported, "Unsupported network target.")
}
fn invalid() -> Failure {
    Failure::new(ErrorCode::Invalid, "Invalid network resource identity.")
}
fn limit() -> Failure {
    Failure::new(
        ErrorCode::ResourceLimit,
        "Network resource budget exceeded.",
    )
}
#[cfg(test)]
mod tests;
