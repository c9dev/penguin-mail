//! KDE Connect's session bus API. A successful call means the daemon
//! accepted the request. The phone does not report delivery here.

use futures::{StreamExt, channel::mpsc, future::join_all};
use gtk::{gio, glib, prelude::*};

const SERVICE: &str = "org.kde.kdeconnect";
const ROOT: &str = "/modules/kdeconnect";
const DAEMON: &str = "org.kde.kdeconnect.daemon";
const DEVICE: &str = "org.kde.kdeconnect.device";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Sms,
    Dial,
}

#[derive(Clone)]
pub(super) struct Phone {
    path: String,
    pub name: String,
    sms: bool,
    share: bool,
}

impl Phone {
    pub fn supports(&self, action: Action) -> bool {
        match action {
            Action::Sms => self.sms,
            Action::Dial => self.share,
        }
    }
}

async fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: &glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    bus.call_future(
        Some(SERVICE),
        path,
        interface,
        method,
        Some(args),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        3000,
    )
    .await
}

async fn property(bus: &gio::DBusConnection, path: &str, key: &str) -> Option<String> {
    let reply = call(
        bus,
        path,
        "org.freedesktop.DBus.Properties",
        "Get",
        &(DEVICE, key).to_variant(),
    )
    .await
    .ok()?;
    reply.get::<(glib::Variant,)>()?.0.get()
}

async fn phone(bus: &gio::DBusConnection, id: &str) -> Option<Phone> {
    let path = format!("{ROOT}/devices/{id}");
    if !glib::Variant::is_object_path(&path) || id.contains('/') {
        return None;
    }
    if property(bus, &path, "type").await?.as_str() != "phone" {
        return None;
    }
    let reply = call(bus, &path, DEVICE, "loadedPlugins", &().to_variant())
        .await
        .ok()?;
    let (plugins,) = reply.get::<(Vec<String>,)>()?;
    let sms = plugins.iter().any(|p| p == "kdeconnect_sms");
    let share = plugins.iter().any(|p| p == "kdeconnect_share");
    if !sms && !share {
        return None;
    }
    let name = property(bus, &path, "name").await?;
    Some(Phone {
        path,
        name,
        sms,
        share,
    })
}

async fn phones(bus: &gio::DBusConnection) -> Vec<Phone> {
    // devices(onlyReachable, onlyPaired) also excludes pairing requests.
    let Ok(reply) = call(bus, ROOT, DAEMON, "devices", &(true, true).to_variant()).await else {
        return Vec::new();
    };
    let Some((ids,)) = reply.get::<(Vec<String>,)>() else {
        return Vec::new();
    };
    let mut phones: Vec<_> = join_all(ids.iter().map(|id| phone(bus, id)))
        .await
        .into_iter()
        .flatten()
        .collect();
    phones.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
    // Two phones of the same model can share the default name.
    for group in phones.chunk_by_mut(|a, b| a.name == b.name) {
        if group.len() > 1 {
            for phone in group {
                if let Some((_, id)) = phone.path.rsplit_once('/') {
                    phone.name = format!("{} ({id})", phone.name);
                }
            }
        }
    }
    phones
}

/// The card owns this future. Coalesce bursts while a read is in flight.
pub(super) async fn watch(update: impl Fn(Vec<Phone>)) {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return;
    };
    let (refresh, mut changes) = mpsc::channel(1);
    let watch = |sender, interface, signal, arg| {
        let refresh = std::cell::RefCell::new(refresh.clone());
        bus.subscribe_to_signal(
            Some(sender),
            Some(interface),
            Some(signal),
            None,
            arg,
            gio::DBusSignalFlags::NONE,
            move |_| {
                let _ = refresh.borrow_mut().try_send(());
            },
        )
    };
    let _daemon = watch(
        "org.freedesktop.DBus",
        "org.freedesktop.DBus",
        "NameOwnerChanged",
        Some(SERVICE),
    );
    let _devices = watch(SERVICE, DAEMON, "deviceListChanged", None);
    let _names = watch(SERVICE, DEVICE, "nameChanged", None);
    let _plugins = watch(SERVICE, DEVICE, "pluginsChanged", None);
    loop {
        update(phones(&bus).await);
        if changes.next().await.is_none() {
            return;
        }
    }
}

pub(super) async fn request(phone: &Phone, number: &str, sms: Option<&str>) -> bool {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
    dispatch(&bus, phone, number, sms).await
}

async fn dispatch(
    bus: &gio::DBusConnection,
    phone: &Phone,
    number: &str,
    sms: Option<&str>,
) -> bool {
    // A phone can disconnect while someone types. Never switch devices
    // under an open editor, even if only one other phone is left.
    let action = if sms.is_some() {
        Action::Sms
    } else {
        Action::Dial
    };
    if !phones(bus)
        .await
        .iter()
        .any(|p| p.path == phone.path && p.supports(action))
    {
        return false;
    }
    match sms {
        Some(text) => {
            // KDE's ConversationAddress is a one-string structure inside
            // a QVariantList. The last argument is the empty attachment list.
            let addresses = vec![(number,).to_variant()];
            let args = (addresses, text, Vec::<glib::Variant>::new()).to_variant();
            call(
                bus,
                &phone.path,
                "org.kde.kdeconnect.device.conversations",
                "sendWithoutConversation",
                &args,
            )
            .await
            .is_ok()
        }
        None => {
            let args = (format!("tel:{number}"),).to_variant();
            call(
                bus,
                &format!("{}/share", phone.path),
                "org.kde.kdeconnect.device.share",
                "shareUrl",
                &args,
            )
            .await
            .is_ok()
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
