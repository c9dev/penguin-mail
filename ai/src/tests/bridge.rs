use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::FakeHost;
use crate::bridge::{serve, serve_mcp};

#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn mcp_server_relays_tools_over_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let host = Arc::new(FakeHost::default());
    let bridge = serve(dir.path(), host.clone()).await.unwrap();
    #[cfg(unix)]
    {
        assert_eq!(mode(&bridge.socket), 0o600);
        assert_eq!(mode(bridge.socket.parent().unwrap()), 0o700);
    }

    let (mut client, server_side) = tokio::io::duplex(64 * 1024);
    let (server_read, server_write) = tokio::io::split(server_side);
    let socket = bridge.socket.clone();
    let server = tokio::spawn(async move { serve_mcp(&socket, server_read, server_write).await });

    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "claude-code", "version": "2.1.278"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "search_mail", "arguments": {"query": "invoice"}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "fail"}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "resources/list"}),
    ];
    for request in &requests {
        client
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
    }

    let (read, write) = tokio::io::split(client);
    let mut lines = BufReader::new(read).lines();
    let mut replies: HashMap<i64, Value> = HashMap::new();
    while replies.len() < 6 {
        let line = lines.next_line().await.unwrap().unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["jsonrpc"], json!("2.0"));
        replies.insert(reply["id"].as_i64().unwrap(), reply);
    }

    assert_eq!(
        replies[&1]["result"],
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "penguin-mail", "version": env!("CARGO_PKG_VERSION")},
        })
    );
    let tools = replies[&2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["name"], json!("search_mail"));
    assert_eq!(tools[0]["description"], json!("Searches mail."));
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["query"]));
    assert_eq!(
        replies[&3]["result"],
        json!({"content": [{"type": "text", "text": "{\"hits\":2}"}], "isError": false})
    );
    assert_eq!(
        replies[&4]["result"],
        json!({"content": [{"type": "text", "text": "no such label"}], "isError": true})
    );
    assert_eq!(replies[&5]["result"], json!({}));
    assert_eq!(replies[&6]["error"]["code"], json!(-32601));

    assert_eq!(
        host.calls(),
        vec![
            ("search_mail".into(), json!({"query": "invoice"})),
            ("fail".into(), json!({})),
        ]
    );

    // Closing stdin ends the server.
    drop(write);
    drop(lines);
    server.await.unwrap().unwrap();

    #[cfg(unix)]
    let socket = bridge.socket.clone();
    drop(bridge);
    #[cfg(unix)]
    {
        assert!(!socket.exists());
        assert!(!socket.parent().unwrap().exists());
    }
    // The Windows pipe lives outside the filesystem; what cleanup leaves
    // is the private dir under the parent the bridge was served on.
    #[cfg(windows)]
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[tokio::test]
async fn tool_calls_fail_cleanly_when_the_app_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("missing.sock");
    let (mut client, server_side) = tokio::io::duplex(4096);
    let (server_read, server_write) = tokio::io::split(server_side);
    let server = tokio::spawn(async move { serve_mcp(&socket, server_read, server_write).await });

    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "x"}});
    client
        .write_all(format!("{call}\nnot json\n").as_bytes())
        .await
        .unwrap();
    let (read, write) = tokio::io::split(client);
    let mut lines = BufReader::new(read).lines();
    let mut replies = Vec::new();
    for _ in 0..2 {
        let line = lines.next_line().await.unwrap().unwrap();
        replies.push(serde_json::from_str::<Value>(&line).unwrap());
    }
    let call = replies.iter().find(|r| r["id"] == json!(1)).unwrap();
    assert_eq!(call["result"]["isError"], json!(true));
    let parse = replies.iter().find(|r| r["id"].is_null()).unwrap();
    assert_eq!(parse["error"]["code"], json!(-32700));
    drop(write);
    drop(lines);
    server.await.unwrap().unwrap();
}

#[cfg(unix)]
mod standing {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    use super::{FakeHost, mode};
    use crate::bridge::{MAX_LINE, serve_standing};

    #[tokio::test]
    async fn the_folder_and_socket_are_private_and_a_stale_socket_is_replaced() {
        let root = tempfile::tempdir().unwrap();
        let socket = root.path().join("penguin-mail").join("mcp.sock");
        std::fs::create_dir(socket.parent().unwrap()).unwrap();
        // A looser folder is tightened, and a dead socket file is cleared.
        std::fs::set_permissions(
            socket.parent().unwrap(),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());

        let bridge = serve_standing(&socket, Arc::new(FakeHost::default()))
            .await
            .unwrap();

        assert_eq!(mode(socket.parent().unwrap()), 0o700);
        assert_eq!(mode(&socket), 0o600);
        let again = serve_standing(&socket, Arc::new(FakeHost::default())).await;
        assert_eq!(
            again.err().map(|e| e.kind()),
            Some(std::io::ErrorKind::AddrInUse)
        );
        drop(bridge);
        assert!(!socket.exists());
    }

    #[tokio::test]
    async fn a_link_where_the_folder_belongs_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.path().join("penguin-mail")).unwrap();
        let socket = root.path().join("penguin-mail").join("mcp.sock");

        let served = serve_standing(&socket, Arc::new(FakeHost::default())).await;

        assert!(served.is_err());
        assert!(!elsewhere.join("mcp.sock").exists());
    }

    #[tokio::test]
    async fn a_request_line_without_an_end_closes_the_connection() {
        let root = tempfile::tempdir().unwrap();
        let socket = root.path().join("penguin-mail").join("mcp.sock");
        let _bridge = serve_standing(&socket, Arc::new(FakeHost::default()))
            .await
            .unwrap();
        let stream = UnixStream::connect(&socket).await.unwrap();
        let (read, mut write) = tokio::io::split(stream);

        // One more byte than a line may hold, and no newline.
        let junk = vec![b'a'; MAX_LINE + 1];
        let _ = write.write_all(&junk).await;
        let mut lines = BufReader::new(read).lines();

        assert_eq!(lines.next_line().await.unwrap(), None, "the server hung up");

        // The next connection still works.
        let stream = UnixStream::connect(&socket).await.unwrap();
        let (read, mut write) = tokio::io::split(stream);
        write
            .write_all(format!("{}\n", json!({"id": 1, "method": "specs"})).as_bytes())
            .await
            .unwrap();
        let line = BufReader::new(read)
            .lines()
            .next_line()
            .await
            .unwrap()
            .unwrap();
        assert!(line.contains("search_mail"));
    }
}

#[tokio::test]
async fn mcp_relays_images_as_image_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let bridge = serve(dir.path(), Arc::new(super::FileHost)).await.unwrap();
    let (mut client, server_side) = tokio::io::duplex(64 * 1024);
    let (read, write) = tokio::io::split(server_side);
    let socket = bridge.socket.clone();
    let server = tokio::spawn(async move { serve_mcp(&socket, read, write).await });
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_mail","arguments":{"query":"photo"}}});
    client
        .write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
    let mut client = BufReader::new(client);
    let mut line = String::new();
    client.read_line(&mut line).await.unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["result"]["content"][1]["type"], "image");
    assert_eq!(reply["result"]["content"][1]["mimeType"], "image/png");
    drop(client);
    server.await.unwrap().unwrap();
}
