//! An isolated D-Bus peer takes the same arguments as KDE Connect.
//! No session bus or paired devices are involved.

use super::*;
use std::cell::{Cell, RefCell};
use std::os::unix::net::UnixStream;
use std::rc::Rc;

async fn peers() -> (gio::DBusConnection, gio::DBusConnection) {
    let (a, b) = UnixStream::pair().unwrap();
    let socket = |fd: UnixStream| {
        fd.set_nonblocking(true).unwrap();
        gio::Socket::from_fd(fd.into())
            .unwrap()
            .connection_factory_create_connection()
    };
    let connect = gio::DBusConnection::new_future;
    let (server, client) = futures::join!(
        connect(
            &socket(a),
            Some(&gio::dbus_generate_guid()),
            gio::DBusConnectionFlags::AUTHENTICATION_SERVER,
            None
        ),
        connect(
            &socket(b),
            None,
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT,
            None
        ),
    );
    (server.unwrap(), client.unwrap())
}

const XML: &str = r#"<node>
<interface name="org.kde.kdeconnect.daemon">
  <method name="devices"><arg type="b"/><arg type="b"/><arg type="as" direction="out"/></method>
</interface>
<interface name="org.kde.kdeconnect.device">
  <property name="name" type="s" access="read"/>
  <property name="type" type="s" access="read"/>
  <method name="loadedPlugins"><arg type="as" direction="out"/></method>
</interface>
<interface name="org.kde.kdeconnect.device.conversations">
  <method name="sendWithoutConversation"><arg type="av"/><arg type="s"/><arg type="av"/></method>
</interface>
<interface name="org.kde.kdeconnect.device.share">
  <method name="shareUrl"><arg type="s"/></method>
</interface>
</node>"#;

#[test]
fn the_chosen_phone_gets_one_address_and_is_never_replaced_on_disconnect() {
    glib::MainContext::new().block_on(async {
        let (server, client) = peers().await;
        let xml = gio::DBusNodeInfo::for_xml(XML).unwrap();
        let interface = |name| xml.lookup_interface(name).unwrap();
        let connected = Rc::new(Cell::new(true));
        let online = connected.clone();
        server
            .register_object(ROOT, &interface(DAEMON))
            .method_call(move |_, _, _, _, _, args, reply| {
                let mut ids = Vec::new();
                if args == (true, true).to_variant() {
                    ids.extend(["other", "desktop"]);
                    if online.get() {
                        ids.push("chosen");
                    }
                }
                reply.return_value(Some(&(ids,).to_variant()));
            })
            .build()
            .unwrap();
        for id in ["other", "desktop", "chosen"] {
            server
                .register_object(&format!("{ROOT}/devices/{id}"), &interface(DEVICE))
                .property(move |_, _, _, _, key| match key {
                    "name" => "Pixel".to_variant(),
                    _ if id == "desktop" => "desktop".to_variant(),
                    _ => "phone".to_variant(),
                })
                .method_call(move |_, _, _, _, _, _, reply| {
                    let mut plugins = vec!["kdeconnect_sms"];
                    if id == "chosen" {
                        plugins.push("kdeconnect_share");
                    }
                    reply.return_value(Some(&(plugins,).to_variant()));
                })
                .build()
                .unwrap();
        }
        let received = Rc::new(RefCell::new(Vec::new()));
        for (suffix, name) in [
            ("", "org.kde.kdeconnect.device.conversations"),
            ("/share", "org.kde.kdeconnect.device.share"),
        ] {
            let calls = received.clone();
            server
                .register_object(&format!("{ROOT}/devices/chosen{suffix}"), &interface(name))
                .method_call(move |_, _, _, _, _, params, reply| {
                    calls.borrow_mut().push(params);
                    reply.return_value(None);
                })
                .build()
                .unwrap();
        }
        let list = phones(&client).await;
        assert_eq!(list.len(), 2);
        let chosen = &list[0];
        assert_eq!(chosen.name, "Pixel (chosen)");
        assert_eq!(list[1].name, "Pixel (other)");
        assert!(!list[1].supports(Action::Dial));
        let number = "+12025550101";
        assert!(dispatch(&client, chosen, number, Some("Ahoj!")).await);
        assert!(dispatch(&client, chosen, number, None).await);
        connected.set(false);
        assert!(!dispatch(&client, chosen, number, Some("Again")).await);
        let calls = received.borrow();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].type_().as_str(), "(avsav)");
        assert_eq!(
            calls[0].child_get::<Vec<glib::Variant>>(0),
            vec![(number,).to_variant()]
        );
        assert_eq!(calls[0].child_get::<String>(1), "Ahoj!");
        assert_eq!(calls[1], ("tel:+12025550101",).to_variant());
    });
}
