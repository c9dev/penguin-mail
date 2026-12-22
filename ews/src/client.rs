//! The mail calls the client needs, typed with Thunderbird's `ews` crate
//! and sent over the account's one connection.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ews::message_xml::ServerBusy;
use ews::response::ResponseCode;
use ews::server_version::ExchangeServerVersion;
use ews::soap::{Envelope, Header};
use ews::{
    BaseFolderId, BaseItemId, BaseShape, CopyMoveItemData, DeleteType, Folder, FolderShape,
    ItemShape, Message, MessageDisposition, MessageXml, MimeContent, Operation, OperationResponse,
    PathToElement, RealItem, ResponseClass,
};
use ews::{
    create_item::CreateItem, delete_item::DeleteItem, get_folder::GetFolder, get_item::GetItem,
    move_item::MoveItem, sync_folder_hierarchy::SyncFolderHierarchy,
    sync_folder_items::SyncFolderItems,
};
use tokio::sync::Mutex;

use crate::{Connection, Credentials, Endpoint, EwsError, connect};

const TYPES_NS: &str = "http://schemas.microsoft.com/exchange/services/2006/types";
const MESSAGES_NS: &str = "http://schemas.microsoft.com/exchange/services/2006/messages";
const SOAP_NS: &str = "http://schemas.xmlsoap.org/soap/envelope/";

/// A mail folder from the hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInfo {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub class: Option<String>,
    pub unread: u32,
    pub total: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChange {
    Upsert(FolderInfo),
    Deleted(String),
}

/// One change to a folder's items. EWS reports a read change as its own
/// kind, not as an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemChange {
    Created(Box<Message>),
    Updated(Box<Message>),
    Deleted(String),
    ReadChanged { id: String, is_read: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemsPage {
    pub changes: Vec<ItemChange>,
    pub state: String,
    /// The page holds the last change in range.
    pub done: bool,
}

/// One page of ids to list in a folder.
#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
    pub folder: &'a str,
    /// Received at or after this time, as ISO 8601 in UTC.
    pub since: Option<&'a str>,
    pub unread: bool,
    /// An AQS query, such as `from:"ann"`.
    pub query: Option<&'a str>,
    pub offset: u32,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitsPage {
    pub ids: Vec<String>,
    /// The page holds the last hit in range.
    pub done: bool,
}

/// What the metadata calls ask for beside the id.
const META_FIELDS: &[&str] = &[
    "item:Subject",
    "message:From",
    "message:ToRecipients",
    "message:CcRecipients",
    "item:DateTimeReceived",
    "item:Size",
    "item:HasAttachments",
    "message:IsRead",
    "item:Flag",
    "message:InternetMessageId",
    "item:Preview",
    "item:InReplyTo",
    "message:References",
    "item:ParentFolderId",
];

fn field(uri: &str) -> PathToElement {
    PathToElement::FieldURI {
        field_URI: uri.to_owned(),
    }
}

fn meta_shape() -> ItemShape {
    let mut props: Vec<PathToElement> = META_FIELDS.iter().map(|f| field(f)).collect();
    for header in ["List-Unsubscribe", "List-Unsubscribe-Post"] {
        props.push(PathToElement::IndexedFieldURI {
            field_URI: "item:InternetMessageHeader".into(),
            field_index: header.into(),
        });
    }
    ItemShape {
        base_shape: BaseShape::IdOnly,
        include_mime_content: None,
        additional_properties: Some(props),
    }
}

fn item_ids(ids: &[String]) -> Vec<BaseItemId> {
    ids.iter()
        .map(|id| BaseItemId::ItemId {
            id: id.clone(),
            change_key: None,
        })
        .collect()
}

fn response_error(e: ews::response::ResponseError) -> EwsError {
    if e.response_code == ResponseCode::ErrorServerBusy
        && let Some(MessageXml::ServerBusy(ServerBusy {
            back_off_milliseconds,
        })) = e.message_xml
    {
        return EwsError::Busy {
            back_off_ms: u64::from(back_off_milliseconds),
        };
    }
    EwsError::Server {
        code: format!("{:?}", e.response_code),
        message: e.message_text,
    }
}

fn parse<R: OperationResponse>(text: &str) -> Result<Vec<ResponseClass<R::Message>>, EwsError> {
    // The `ews` crate panics on an answer with no SOAP header; a server's
    // answer must not take the sync down.
    let parsed = std::panic::catch_unwind(|| Envelope::<R>::from_xml_document(text.as_bytes()))
        .unwrap_or_else(|_| Err(ews::Error::UnexpectedResponse(Vec::new())));
    match parsed {
        Ok(envelope) => Ok(envelope.body.into_response_messages()),
        Err(ews::Error::RequestFault(fault)) => {
            let code = fault.detail.as_ref().and_then(|d| d.response_code);
            if code == Some(ResponseCode::ErrorServerBusy)
                && let Some(MessageXml::ServerBusy(busy)) =
                    fault.detail.as_ref().and_then(|d| d.message_xml.clone())
            {
                return Err(EwsError::Busy {
                    back_off_ms: u64::from(busy.back_off_milliseconds),
                });
            }
            Err(EwsError::Server {
                code: code.map_or_else(|| fault.faultcode.clone(), |c| format!("{c:?}")),
                message: fault.faultstring,
            })
        }
        Err(other) => Err(EwsError::BadAnswer(other.to_string())),
    }
}

/// The messages of the successes, or the first error.
fn all_ok<M>(classes: Vec<ResponseClass<M>>) -> Result<Vec<M>, EwsError> {
    classes
        .into_iter()
        .map(|class| match class {
            ResponseClass::Success(m) | ResponseClass::Warning(m) => Ok(m),
            ResponseClass::Error(e) => Err(response_error(e)),
        })
        .collect()
}

/// The messages of the successes. An item the server no longer has is
/// skipped; any other error stops the call.
fn present<M>(classes: Vec<ResponseClass<M>>) -> Result<Vec<M>, EwsError> {
    let mut out = Vec::new();
    for class in classes {
        match class {
            ResponseClass::Success(m) | ResponseClass::Warning(m) => out.push(m),
            ResponseClass::Error(e) if e.response_code == ResponseCode::ErrorItemNotFound => {}
            ResponseClass::Error(e) => return Err(response_error(e)),
        }
    }
    Ok(out)
}

fn messages_of(items: ews::Items) -> impl Iterator<Item = Message> {
    items.inner.into_iter().map(RealItem::into_inner_message)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// One account's calls. It connects when the first call needs it, so
/// building one touches no network.
pub struct EwsClient {
    endpoint: Endpoint,
    creds: Credentials,
    connection: Mutex<Option<Connection>>,
    /// Wakes the call in flight when the connection is reset.
    reset: tokio::sync::Notify,
}

impl EwsClient {
    pub fn new(endpoint: Endpoint, creds: Credentials) -> Self {
        Self {
            endpoint,
            creds,
            connection: Mutex::new(None),
            reset: tokio::sync::Notify::new(),
        }
    }

    /// Ends the call in flight and drops the connection, so the next call
    /// signs in again. A computer that slept leaves a socket to the old
    /// network that never answers and never reports a reset.
    pub fn reset(&self) {
        self.reset.notify_waiters();
        if let Ok(mut idle) = self.connection.try_lock() {
            *idle = None;
        }
    }

    async fn send(&self, xml: Vec<u8>) -> Result<String, EwsError> {
        let xml = String::from_utf8(xml).map_err(|e| EwsError::BadAnswer(e.to_string()))?;
        let mut guard = self.connection.lock().await;
        let mut kept = guard.take();
        let work = async {
            let connection = match kept.as_mut() {
                Some(connection) => connection,
                None => kept.insert(connect(&self.endpoint, self.creds.clone()).await?),
            };
            connection.post(xml).await
        };
        let outcome = tokio::select! {
            answer = work => Some(answer),
            () = self.reset.notified() => None,
        };
        match outcome {
            Some(answer) => {
                *guard = kept;
                answer
            }
            None => Err(EwsError::Network("the connection was reset".into())),
        }
    }

    async fn call<O: Operation>(
        &self,
        body: O,
    ) -> Result<Vec<ResponseClass<<O::Response as OperationResponse>::Message>>, EwsError> {
        let envelope = Envelope {
            headers: vec![Header::RequestServerVersion {
                version: ExchangeServerVersion::Exchange2013_SP1,
            }],
            body,
        };
        let xml = envelope
            .as_xml_document()
            .map_err(|e| EwsError::BadAnswer(e.to_string()))?;
        parse::<O::Response>(&self.send(xml).await?)
    }

    /// A call written by hand, for what `ews` 0.1.2 cannot say: `body` is
    /// the operation's element, with the `m:` and `t:` prefixes bound.
    async fn raw<R: OperationResponse>(
        &self,
        body: &str,
    ) -> Result<Vec<ResponseClass<R::Message>>, EwsError> {
        let xml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="{SOAP_NS}" xmlns:t="{TYPES_NS}" xmlns:m="{MESSAGES_NS}"><soap:Header><t:RequestServerVersion Version="Exchange2013_SP1"/></soap:Header><soap:Body>{body}</soap:Body></soap:Envelope>"#
        );
        parse::<R>(&self.send(xml.into_bytes()).await?)
    }

    /// The mail folders that changed since `state`, and the state to keep.
    pub async fn sync_folder_hierarchy(
        &self,
        state: Option<&str>,
    ) -> Result<(Vec<FolderChange>, String), EwsError> {
        use ews::sync_folder_hierarchy::Change;
        let mut state = state.map(str::to_owned);
        let mut changes = Vec::new();
        loop {
            let op = SyncFolderHierarchy {
                folder_shape: FolderShape {
                    base_shape: BaseShape::Default,
                    additional_properties: None,
                },
                sync_folder_id: None,
                sync_state: state.clone(),
            };
            let page = all_ok(self.call(op).await?)?
                .into_iter()
                .next()
                .ok_or_else(|| EwsError::BadAnswer("no hierarchy answer".into()))?;
            for change in page.changes.inner {
                match change {
                    Change::Create { folder } | Change::Update { folder } => {
                        if let Folder::Folder {
                            folder_id: Some(id),
                            parent_folder_id,
                            folder_class,
                            display_name,
                            total_count,
                            unread_count,
                            ..
                        } = folder
                        {
                            // Calendars, contacts and tasks come as other variants.
                            if folder_class
                                .as_deref()
                                .is_none_or(|c| c.starts_with("IPF.Note"))
                            {
                                changes.push(FolderChange::Upsert(FolderInfo {
                                    id: id.id,
                                    parent_id: parent_folder_id.map(|p| p.id),
                                    name: display_name.unwrap_or_default(),
                                    class: folder_class,
                                    unread: unread_count.unwrap_or(0),
                                    total: total_count.unwrap_or(0),
                                }));
                            }
                        }
                    }
                    Change::Delete { folder_id } => {
                        changes.push(FolderChange::Deleted(folder_id.id))
                    }
                }
            }
            state = Some(page.sync_state);
            if page.includes_last_folder_in_range {
                return Ok((changes, state.unwrap_or_default()));
            }
        }
    }

    /// One page of item changes in a folder since `state`. `bare` asks for
    /// ids only.
    pub async fn sync_folder_items(
        &self,
        folder_id: &str,
        state: Option<&str>,
        max: u16,
        bare: bool,
    ) -> Result<ItemsPage, EwsError> {
        use ews::sync_folder_items::Change;
        let op = SyncFolderItems {
            // A first read only wants a place in the folder's changes.
            item_shape: if bare {
                ItemShape {
                    base_shape: BaseShape::IdOnly,
                    additional_properties: None,
                    ..Default::default()
                }
            } else {
                meta_shape()
            },
            sync_folder_id: BaseFolderId::new_folder(folder_id),
            sync_state: state.map(str::to_owned),
            ignore: None,
            max_changes_returned: max,
            sync_scope: None,
        };
        let page = all_ok(self.call(op).await?)?
            .into_iter()
            .next()
            .ok_or_else(|| EwsError::BadAnswer("no sync answer".into()))?;
        let changes = page
            .changes
            .inner
            .into_iter()
            .map(|change| match change {
                Change::Create { item } => ItemChange::Created(Box::new(item.into_inner_message())),
                Change::Update { item } => ItemChange::Updated(Box::new(item.into_inner_message())),
                Change::Delete { item_id } => ItemChange::Deleted(item_id.id),
                Change::ReadFlagChange { item_id, is_read } => ItemChange::ReadChanged {
                    id: item_id.id,
                    is_read,
                },
            })
            .collect();
        Ok(ItemsPage {
            changes,
            state: page.sync_state,
            done: page.includes_last_item_in_range,
        })
    }

    /// Metadata for items by id; an item the server no longer has is left out.
    pub async fn get_meta(&self, ids: &[String]) -> Result<Vec<Message>, EwsError> {
        let op = GetItem {
            item_shape: meta_shape(),
            item_ids: item_ids(ids),
        };
        Ok(present(self.call(op).await?)?
            .into_iter()
            .flat_map(|m| messages_of(m.items))
            .collect())
    }

    /// The MIME of items by id, as (id, bytes). An item the server no
    /// longer has is left out.
    pub async fn get_mime(&self, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, EwsError> {
        let op = GetItem {
            item_shape: ItemShape {
                base_shape: BaseShape::IdOnly,
                include_mime_content: Some(true),
                additional_properties: None,
            },
            item_ids: item_ids(ids),
        };
        let mut out = Vec::new();
        for message in present(self.call(op).await?)?
            .into_iter()
            .flat_map(|m| messages_of(m.items))
        {
            let (Some(id), Some(mime)) = (message.item_id, message.mime_content) else {
                continue;
            };
            let clean: String = mime.content.split_whitespace().collect();
            let bytes = STANDARD
                .decode(clean)
                .map_err(|e| EwsError::BadAnswer(format!("MIME content: {e}")))?;
            out.push((id.id, bytes));
        }
        Ok(out)
    }

    /// Marks messages read or unread. Written by hand to set
    /// `SuppressReadReceipts`: without it Exchange sends the sender a read
    /// receipt itself, past the app's own prompt.
    pub async fn set_read(&self, ids: &[String], read: bool) -> Result<(), EwsError> {
        let changes: String = ids
            .iter()
            .map(|id| {
                format!(
                    r#"<t:ItemChange><t:ItemId Id="{}"/><t:Updates><t:SetItemField><t:FieldURI FieldURI="message:IsRead"/><t:Message><t:IsRead>{read}</t:IsRead></t:Message></t:SetItemField></t:Updates></t:ItemChange>"#,
                    escape(id)
                )
            })
            .collect();
        let body = format!(
            r#"<m:UpdateItem MessageDisposition="SaveOnly" ConflictResolution="AutoResolve" SuppressReadReceipts="true"><m:ItemChanges>{changes}</m:ItemChanges></m:UpdateItem>"#
        );
        all_ok(
            self.raw::<ews::update_item::UpdateItemResponse>(&body)
                .await?,
        )
        .map(drop)
    }

    /// Flags or unflags messages. Written by hand: `ews` 0.1.2 leaves the
    /// `t:` prefix off `FlagStatus`, which Exchange reads in the wrong
    /// namespace.
    pub async fn set_flag(&self, ids: &[String], flagged: bool) -> Result<(), EwsError> {
        let status = if flagged { "Flagged" } else { "NotFlagged" };
        let changes: String = ids
            .iter()
            .map(|id| {
                format!(
                    r#"<t:ItemChange><t:ItemId Id="{}"/><t:Updates><t:SetItemField><t:FieldURI FieldURI="item:Flag"/><t:Message><t:Flag><t:FlagStatus>{status}</t:FlagStatus></t:Flag></t:Message></t:SetItemField></t:Updates></t:ItemChange>"#,
                    escape(id)
                )
            })
            .collect();
        let body = format!(
            r#"<m:UpdateItem MessageDisposition="SaveOnly" ConflictResolution="AutoResolve"><m:ItemChanges>{changes}</m:ItemChanges></m:UpdateItem>"#
        );
        all_ok(
            self.raw::<ews::update_item::UpdateItemResponse>(&body)
                .await?,
        )
        .map(drop)
    }

    /// Moves items; the new ids come back in order. A move gives an item a
    /// new id.
    pub async fn move_items(
        &self,
        ids: &[String],
        to_folder_id: &str,
    ) -> Result<Vec<String>, EwsError> {
        let op = MoveItem {
            inner: CopyMoveItemData {
                to_folder_id: BaseFolderId::new_folder(to_folder_id),
                item_ids: item_ids(ids),
                return_new_item_ids: None,
            },
        };
        Ok(all_ok(self.call(op).await?)?
            .into_iter()
            .flat_map(|m| messages_of(m.items))
            .filter_map(|m| m.item_id.map(|i| i.id))
            .collect())
    }

    /// Deletes to Deleted Items, or for good when `hard`.
    pub async fn delete(&self, ids: &[String], hard: bool) -> Result<(), EwsError> {
        let op = DeleteItem {
            delete_type: if hard {
                DeleteType::HardDelete
            } else {
                DeleteType::MoveToDeletedItems
            },
            send_meeting_cancellations: None,
            affected_task_occurrences: None,
            suppress_read_receipts: Some(true),
            item_ids: item_ids(ids),
        };
        all_ok(self.call(op).await?).map(drop)
    }

    fn mime_item(mime: &[u8], draft: bool) -> RealItem {
        let extended_property = draft.then(|| {
            // PR_MESSAGE_FLAGS = MSGFLAG_UNSENT: Outlook then shows a draft.
            vec![ews::ExtendedProperty {
                extended_field_URI: ews::ExtendedFieldURI {
                    distinguished_property_set_id: None,
                    property_set_id: None,
                    property_tag: Some("0x0E07".into()),
                    property_name: None,
                    property_id: None,
                    property_type: Some(ews::PropertyType::Integer),
                },
                value: "8".into(),
            }]
        });
        RealItem::Message(Message {
            mime_content: Some(MimeContent {
                character_set: Some("UTF-8".into()),
                content: STANDARD.encode(mime),
            }),
            extended_property,
            ..Default::default()
        })
    }

    /// Sends a message and keeps a copy in Sent Items.
    pub async fn send_mime(&self, mime: &[u8]) -> Result<(), EwsError> {
        let op = CreateItem {
            message_disposition: Some(MessageDisposition::SendAndSaveCopy),
            saved_item_folder_id: Some(BaseFolderId::new_distinguished("sentitems")),
            items: vec![Self::mime_item(mime, false)],
        };
        all_ok(self.call(op).await?).map(drop)
    }

    /// Sends a draft the server holds, to every recipient it lists, Bcc
    /// included, and files the copy in Sent Items. `ews` 0.1.2 has no
    /// SendItem, so the call and its short answer are handwritten.
    pub async fn send_item(&self, id: &str) -> Result<(), EwsError> {
        let body = format!(
            r#"<m:SendItem SaveItemToFolder="true"><m:ItemIds><t:ItemId Id="{}"/></m:ItemIds><m:SavedItemFolderId><t:DistinguishedFolderId Id="sentitems"/></m:SavedItemFolderId></m:SendItem>"#,
            escape(id)
        );
        let xml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="{SOAP_NS}" xmlns:t="{TYPES_NS}" xmlns:m="{MESSAGES_NS}"><soap:Header><t:RequestServerVersion Version="Exchange2013_SP1"/></soap:Header><soap:Body>{body}</soap:Body></soap:Envelope>"#
        );
        let answer = self.send(xml.into_bytes()).await?;
        let between = |open: &str, close: &str| {
            let from = answer.find(open)? + open.len();
            Some(answer[from..from + answer[from..].find(close)?].to_string())
        };
        match between("ResponseClass=\"", "\"").as_deref() {
            Some("Success" | "Warning") => Ok(()),
            Some(_) => Err(EwsError::Server {
                code: between("<m:ResponseCode>", "</m:ResponseCode>").unwrap_or_default(),
                message: between("<m:MessageText>", "</m:MessageText>").unwrap_or_default(),
            }),
            None => Err(EwsError::BadAnswer("no send answer".into())),
        }
    }

    /// Saves a draft in Drafts and returns its id.
    pub async fn save_draft(&self, mime: &[u8]) -> Result<String, EwsError> {
        let op = CreateItem {
            message_disposition: Some(MessageDisposition::SaveOnly),
            saved_item_folder_id: Some(BaseFolderId::new_distinguished("drafts")),
            items: vec![Self::mime_item(mime, true)],
        };
        all_ok(self.call(op).await?)?
            .into_iter()
            .flat_map(|m| messages_of(m.items))
            .find_map(|m| m.item_id.map(|i| i.id))
            .ok_or_else(|| EwsError::BadAnswer("the saved draft has no id".into()))
    }

    pub async fn delete_draft(&self, id: &str) -> Result<(), EwsError> {
        self.delete(&[id.to_owned()], true).await
    }

    /// One page of item ids in a folder, newest first. `ews` 0.1.2's FindItem has no
    /// restriction or QueryString, so this one request is written by hand.
    pub async fn list(&self, what: &Listing<'_>) -> Result<HitsPage, EwsError> {
        let mut conditions = String::new();
        if let Some(since) = what.since {
            conditions += &format!(
                r#"<t:IsGreaterThanOrEqualTo><t:FieldURI FieldURI="item:DateTimeReceived"/><t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:IsGreaterThanOrEqualTo>"#,
                escape(since)
            );
        }
        if what.unread {
            conditions += r#"<t:IsEqualTo><t:FieldURI FieldURI="message:IsRead"/><t:FieldURIOrConstant><t:Constant Value="false"/></t:FieldURIOrConstant></t:IsEqualTo>"#;
        }
        let restriction = match conditions.is_empty() {
            true => String::new(),
            false => format!("<m:Restriction><t:And>{conditions}</t:And></m:Restriction>"),
        };
        let query = what
            .query
            .map(|q| format!("<m:QueryString>{}</m:QueryString>", escape(q)))
            .unwrap_or_default();
        let body = format!(
            r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{max}" Offset="{offset}" BasePoint="Beginning"/>{restriction}<m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds><t:FolderId Id="{id}"/></m:ParentFolderIds>{query}</m:FindItem>"#,
            max = what.max,
            offset = what.offset,
            id = escape(what.folder),
        );
        let page = all_ok(self.raw::<ews::find_item::FindItemResponse>(&body).await?)?
            .into_iter()
            .next()
            .ok_or_else(|| EwsError::BadAnswer("no find answer".into()))?;
        let done = page.root_folder.includes_last_item_in_range.unwrap_or(true);
        let ids = messages_of(page.root_folder.items)
            .filter_map(|m| m.item_id.map(|i| i.id))
            .collect();
        Ok(HitsPage { ids, done })
    }

    /// The ids of well-known folders (`inbox`, `sentitems`, `drafts`,
    /// `deleteditems`, `junkemail`, `archive`), in order; `None` for one the
    /// server does not have.
    pub async fn distinguished_all(&self, names: &[&str]) -> Result<Vec<Option<String>>, EwsError> {
        let op = GetFolder {
            folder_shape: FolderShape {
                base_shape: BaseShape::IdOnly,
                additional_properties: None,
            },
            folder_ids: names
                .iter()
                .map(|n| BaseFolderId::new_distinguished(*n))
                .collect(),
        };
        self.call(op)
            .await?
            .into_iter()
            .map(|class| match class {
                ResponseClass::Success(m) | ResponseClass::Warning(m) => {
                    Ok(m.folders.inner.into_iter().find_map(|f| match f {
                        Folder::Folder { folder_id, .. } => folder_id.map(|i| i.id),
                        _ => None,
                    }))
                }
                ResponseClass::Error(e) if e.response_code == ResponseCode::ErrorFolderNotFound => {
                    Ok(None)
                }
                ResponseClass::Error(e) => Err(response_error(e)),
            })
            .collect()
    }

    /// The id of one well-known folder.
    pub async fn distinguished(&self, name: &str) -> Result<String, EwsError> {
        self.distinguished_all(&[name])
            .await?
            .into_iter()
            .next()
            .flatten()
            .ok_or_else(|| EwsError::Server {
                code: "ErrorFolderNotFound".into(),
                message: format!("no {name} folder"),
            })
    }
}
