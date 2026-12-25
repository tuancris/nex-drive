//! A vault is a private channel owned by the user.
use crate::{Tg, err};
use async_trait::async_trait;
use grammers_tl_types::{enums, functions as f, types};
use nex_core::model::{WIRE_CHUNK, random_i64};
use nex_core::remote::*;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

/// Placed in the channel description so other devices recognize the vault even if the channel was renamed.
const MARK: &str = "nexdrive-vault-v1";
/// A download request that takes longer is sent a second time on another connection.
const STALL: std::time::Duration = std::time::Duration::from_secs(8);

#[derive(Clone)]
struct Loc {
    dc: i32,
    file: enums::InputFileLocation,
    thumb: Option<enums::InputFileLocation>,
}

pub struct Vault {
    tg: Arc<Tg>,
    id: i64,
    hash: i64,
    max_parts: u32,
    locs: Mutex<HashMap<i32, Loc>>,
}

impl Vault {
    /// Finds the existing vault; only creates one after going through the whole chat list without finding it.
    pub async fn open(tg: Arc<Tg>, hint: Option<(i64, i64)>) -> RResult<Vault> {
        let mut found = None;
        if let Some((id, hash)) = hint
            && Self::check(&tg, id, hash).await?
        {
            found = Some((id, hash));
        }
        if found.is_none() {
            found = Self::find(&tg).await?;
        }
        let (id, hash) = match found {
            Some(v) => v,
            None => Self::create(&tg).await?,
        };
        let premium = matches!(
            tg.call(&f::users::GetUsers { id: vec![enums::InputUser::UserSelf] }).await.map_err(err)?.first(),
            Some(enums::User::User(u)) if u.premium
        );
        Ok(Vault { tg, id, hash, max_parts: if premium { 8000 } else { 4000 }, locs: Default::default() })
    }

    /// Reopens a known vault without the network, so the app can start offline.
    pub fn known(tg: Arc<Tg>, (id, hash): (i64, i64), max_parts: u32) -> Vault {
        Vault { tg, id, hash, max_parts, locs: Default::default() }
    }

    /// See [`Tg::reconnect`].
    pub fn reconnect(&self) {
        self.tg.reconnect();
    }

    pub fn hint(&self) -> (i64, i64) {
        (self.id, self.hash)
    }

    async fn check(tg: &Tg, id: i64, hash: i64) -> RResult<bool> {
        match Self::about(tg, id, hash).await {
            Ok(about) => Ok(about.is_some_and(|a| a.contains(MARK))),
            Err(RemoteErr::Other(_)) => Ok(false), // the channel was deleted or left
            Err(e) => Err(e),
        }
    }

    async fn find(tg: &Tg) -> RResult<Option<(i64, i64)>> {
        let mut seen: Vec<i64> = vec![];
        for folder in [0, 1] {
            let mut req = f::messages::GetDialogs {
                exclude_pinned: false,
                folder_id: Some(folder),
                offset_date: 0,
                offset_id: 0,
                offset_peer: enums::InputPeer::Empty,
                limit: 100,
                hash: 0,
            };
            loop {
                let (dialogs, messages, chats, users, more) = match tg.call(&req).await {
                    Ok(enums::messages::Dialogs::Dialogs(d)) => (d.dialogs, d.messages, d.chats, d.users, false),
                    Ok(enums::messages::Dialogs::Slice(d)) => (d.dialogs, d.messages, d.chats, d.users, true),
                    Ok(_) => break,
                    Err(e) => match err(e) {
                        RemoteErr::Flood(s) if s <= 60 => {
                            tokio::time::sleep(std::time::Duration::from_secs(s + 1)).await;
                            continue;
                        }
                        e => return Err(e),
                    },
                };
                for c in &chats {
                    let enums::Chat::Channel(c) = c else { continue };
                    let Some(hash) = c.access_hash.filter(|_| c.creator && c.broadcast && c.username.is_none()) else { continue };
                    if seen.contains(&c.id) {
                        continue;
                    }
                    seen.push(c.id);
                    if Self::check(tg, c.id, hash).await? {
                        return Ok(Some((c.id, hash)));
                    }
                }
                let last = dialogs.iter().rev().find_map(|d| match d {
                    enums::Dialog::Dialog(d) => Some((d.peer.clone(), d.top_message)),
                    _ => None,
                });
                let Some((peer, top)) = last.filter(|_| more) else { break };
                let date = messages.iter().find_map(|m| match m {
                    enums::Message::Message(m) if m.id == top && m.peer_id == peer => Some(m.date),
                    enums::Message::Service(m) if m.id == top && m.peer_id == peer => Some(m.date),
                    _ => None,
                });
                let Some(date) = date else { break };
                let next = input_peer(&peer, &chats, &users);
                if req.offset_id == top && req.offset_peer == next {
                    break;
                }
                req.offset_id = top;
                req.offset_date = date;
                req.offset_peer = next;
                req.exclude_pinned = true;
            }
        }
        Ok(None)
    }

    async fn create(tg: &Tg) -> RResult<(i64, i64)> {
        Self::make(tg, "NexDrive", &format!("NexDrive storage. Do not delete this channel. {MARK}")).await
    }
    async fn make(tg: &Tg, title: &str, about: &str) -> RResult<(i64, i64)> {
        let r = tg
            .call(&f::channels::CreateChannel {
                broadcast: true,
                megagroup: false,
                for_import: false,
                forum: false,
                title: title.into(),
                about: about.into(),
                geo_point: None,
                address: None,
                ttl_period: None,
            })
            .await
            .map_err(err)?;
        first_channel(r).map(|c| c.0).ok_or_else(|| RemoteErr::Other("createChannel".into()))
    }

    async fn about(tg: &Tg, id: i64, hash: i64) -> RResult<Option<String>> {
        let channel = types::InputChannel { channel_id: id, access_hash: hash }.into();
        let enums::messages::ChatFull::Full(full) = tg.call(&f::channels::GetFullChannel { channel }).await.map_err(err)?;
        Ok(match full.full_chat {
            enums::ChatFull::ChannelFull(c) => Some(c.about),
            _ => None,
        })
    }

    fn peer(&self) -> enums::InputPeer {
        types::InputPeerChannel { channel_id: self.id, access_hash: self.hash }.into()
    }
    fn channel(&self) -> enums::InputChannel {
        types::InputChannel { channel_id: self.id, access_hash: self.hash }.into()
    }

    fn convert(&self, m: enums::Message) -> RemoteMsg {
        match m {
            enums::Message::Message(m) => {
                let mut file = None;
                if let Some((name, size, loc)) = m.media.and_then(|x| media(x, m.id)) {
                    file = Some((name, size));
                    let mut l = self.locs.lock();
                    if l.len() > 5000 {
                        l.clear();
                    }
                    l.insert(m.id, loc);
                }
                RemoteMsg { id: m.id, date: m.date as i64, text: m.message, file }
            }
            enums::Message::Service(m) => RemoteMsg { id: m.id, date: m.date as i64, text: String::new(), file: None },
            enums::Message::Empty(m) => RemoteMsg { id: m.id, date: 0, text: String::new(), file: None },
        }
    }

    async fn loc(&self, msg: i32, fresh: bool) -> RResult<Loc> {
        if !fresh && let Some(l) = self.locs.lock().get(&msg) {
            return Ok(l.clone());
        }
        self.locs.lock().remove(&msg);
        let id = vec![types::InputMessageId { id: msg }.into()];
        let r = self.tg.call(&f::channels::GetMessages { channel: self.channel(), id }).await.map_err(err)?;
        for m in list(r) {
            self.convert(m);
        }
        self.locs.lock().get(&msg).cloned().ok_or(RemoteErr::NotFound)
    }

    async fn get(&self, msg: i32, offset: u64, len: u32, thumb: bool) -> RResult<Option<Vec<u8>>> {
        let mut dc = None;
        let mut fresh = false;
        for _ in 0..4 {
            let l = self.loc(msg, fresh).await?;
            let Some(location) = (if thumb { l.thumb } else { Some(l.file) }) else { return Ok(None) };
            let req = f::upload::GetFile {
                precise: len as u64 != WIRE_CHUNK || offset % WIRE_CHUNK != 0,
                cdn_supported: false,
                location,
                offset: offset as i64,
                limit: len as i32,
            };
            // A connection sometimes stalls while the others are fine. Ask again on the next one instead of waiting.
            let (first, second) = (self.tg.bulk(dc.unwrap_or(l.dc), &req), async {
                tokio::time::sleep(STALL).await;
                self.tg.bulk(dc.unwrap_or(l.dc), &req).await
            });
            let r = tokio::select! {
                r = first => r,
                r = second => r,
            };
            match r {
                Ok(enums::upload::File::File(f)) => return Ok(Some(f.bytes)),
                Ok(_) => return Err(RemoteErr::Other("CDN".into())),
                // file_reference expired: fetch the message again to get a new one.
                Err(e) if e.is("FILE_REFERENCE_*") => fresh = true,
                Err(grammers_mtsender::InvocationError::Rpc(e)) if e.code == 303 && e.value.is_some() => {
                    dc = e.value.map(|v| v as i32)
                }
                Err(e) => return Err(err(e)),
            }
        }
        Err(RemoteErr::Net("getFile".into()))
    }

    async fn uploaded(&self, up: &Uploaded, thumb: Option<Vec<u8>>) -> RResult<enums::InputMedia> {
        let thumb = match thumb {
            Some(t) if t.len() < 200 << 10 => {
                let id = random_i64();
                self.save_part(id, 0, 1, false, t).await?;
                Some(types::InputFile { id, parts: 1, name: "t.jpg".into(), md5_checksum: String::new() }.into())
            }
            _ => None,
        };
        let (id, parts, name) = (up.file_id, up.parts, up.name.clone());
        let file = if up.big {
            types::InputFileBig { id, parts, name }.into()
        } else {
            types::InputFile { id, parts, name, md5_checksum: String::new() }.into()
        };
        if up.look == Look::Photo {
            return Ok(types::InputMediaUploadedPhoto { spoiler: false, live_photo: false, file, stickers: None, ttl_seconds: None, video: None }.into());
        }
        let mut attributes = vec![types::DocumentAttributeFilename { file_name: up.name.clone() }.into()];
        if let Look::Video { w, h, secs } = up.look {
            attributes.push(
                types::DocumentAttributeVideo {
                    round_message: false,
                    supports_streaming: true,
                    nosound: false,
                    duration: secs,
                    w,
                    h,
                    preload_prefix_size: None,
                    video_start_ts: None,
                    video_codec: None,
                }
                .into(),
            );
        }
        let video = matches!(up.look, Look::Video { .. });
        Ok(types::InputMediaUploadedDocument {
            nosound_video: video, // a silent video stays a video instead of becoming a GIF
            force_file: !video,   // keep every byte as is, do not let Telegram recompress it
            spoiler: false,
            file,
            thumb,
            mime_type: up.mime.clone(),
            attributes,
            stickers: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        }
        .into())
    }

    async fn send_media(&self, media: enums::InputMedia, caption: &str, random_id: i64) -> RResult<Option<i32>> {
        let req = f::messages::SendMedia {
            silent: true,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: self.peer(),
            reply_to: None,
            media,
            message: caption.into(),
            random_id,
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
        };
        let r = self.tg.call(&req).await.map_err(err)?;
        Ok(new_id(&r, random_id))
    }
}

/// The first channel in a response, with its title.
fn first_channel(u: enums::Updates) -> Option<(Chan, String)> {
    let chats = match u {
        enums::Updates::Updates(u) => u.chats,
        enums::Updates::Combined(u) => u.chats,
        _ => vec![],
    };
    chats.into_iter().find_map(channel_of)
}
fn channel_of(c: enums::Chat) -> Option<(Chan, String)> {
    match c {
        enums::Chat::Channel(c) => Some(((c.id, c.access_hash?), c.title)),
        _ => None,
    }
}

fn input_peer(p: &enums::Peer, chats: &[enums::Chat], users: &[enums::User]) -> enums::InputPeer {
    match p {
        enums::Peer::User(u) => users.iter().find_map(|x| match x {
            enums::User::User(x) if x.id == u.user_id => {
                Some(types::InputPeerUser { user_id: x.id, access_hash: x.access_hash.unwrap_or(0) }.into())
            }
            _ => None,
        }),
        enums::Peer::Chat(c) => Some(types::InputPeerChat { chat_id: c.chat_id }.into()),
        enums::Peer::Channel(c) => chats.iter().find_map(|x| match x {
            enums::Chat::Channel(x) if x.id == c.channel_id => {
                Some(types::InputPeerChannel { channel_id: x.id, access_hash: x.access_hash.unwrap_or(0) }.into())
            }
            _ => None,
        }),
    }
    .unwrap_or(enums::InputPeer::Empty)
}

fn list(m: enums::messages::Messages) -> Vec<enums::Message> {
    use enums::messages::Messages::*;
    match m {
        Messages(m) => m.messages,
        Slice(m) => m.messages,
        ChannelMessages(m) => m.messages,
        NotModified(_) => vec![],
    }
}

/// The largest photo size that can be downloaded: (type, bytes).
fn largest(sizes: &[enums::PhotoSize]) -> Option<(String, u64)> {
    sizes
        .iter()
        .filter_map(|s| match s {
            enums::PhotoSize::Size(s) => Some((s.r#type.clone(), s.size as u64)),
            enums::PhotoSize::Progressive(s) => Some((s.r#type.clone(), s.sizes.iter().max().copied()? as u64)),
            _ => None,
        })
        .max_by_key(|s| s.1)
}

fn media(m: enums::MessageMedia, msg: i32) -> Option<(String, u64, Loc)> {
    match m {
        enums::MessageMedia::Document(m) => {
            let Some(enums::Document::Document(d)) = m.document else { return None };
            let name = d.attributes.iter().find_map(|a| match a {
                enums::DocumentAttribute::Filename(n) => Some(n.file_name.clone()),
                _ => None,
            });
            let ext = d.mime_type.rsplit('/').next().unwrap_or("bin").to_string();
            let at = |thumb_size: String| {
                enums::InputFileLocation::from(types::InputDocumentFileLocation {
                    id: d.id,
                    access_hash: d.access_hash,
                    file_reference: d.file_reference.clone(),
                    thumb_size,
                })
            };
            let thumb = d.thumbs.as_deref().and_then(largest).map(|s| at(s.0));
            Some((name.unwrap_or_else(|| format!("telegram-{msg}.{ext}")), d.size as u64, Loc { dc: d.dc_id, file: at(String::new()), thumb }))
        }
        enums::MessageMedia::Photo(m) => {
            let Some(enums::Photo::Photo(p)) = m.photo else { return None };
            let (kind, size) = largest(&p.sizes)?;
            let at = |thumb_size: String| {
                enums::InputFileLocation::from(types::InputPhotoFileLocation {
                    id: p.id,
                    access_hash: p.access_hash,
                    file_reference: p.file_reference.clone(),
                    thumb_size,
                })
            };
            let small = p.sizes.iter().any(|s| matches!(s, enums::PhotoSize::Size(s) if s.r#type == "m"));
            Some((format!("telegram-{msg}.jpg"), size, Loc { dc: p.dc_id, file: at(kind), thumb: small.then(|| at("m".into())) }))
        }
        _ => None,
    }
}

/// What is needed to post the media of a message again.
fn staged(m: enums::MessageMedia) -> Option<Staged> {
    match m {
        enums::MessageMedia::Document(types::MessageMediaDocument { document: Some(enums::Document::Document(d)), .. }) => {
            Some(Staged { id: d.id, access_hash: d.access_hash, reference: d.file_reference, photo: false })
        }
        enums::MessageMedia::Photo(types::MessageMediaPhoto { photo: Some(enums::Photo::Photo(p)), .. }) => {
            Some(Staged { id: p.id, access_hash: p.access_hash, reference: p.file_reference, photo: true })
        }
        _ => None,
    }
}

fn document(d: &Staged) -> enums::InputMedia {
    if d.photo {
        let id = types::InputPhoto { id: d.id, access_hash: d.access_hash, file_reference: d.reference.clone() }.into();
        return types::InputMediaPhoto { spoiler: false, live_photo: false, id, ttl_seconds: None, video: None }.into();
    }
    types::InputMediaDocument {
        spoiler: false,
        id: types::InputDocument { id: d.id, access_hash: d.access_hash, file_reference: d.reference.clone() }.into(),
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
        query: None,
    }
    .into()
}

fn new_id(u: &enums::Updates, rid: i64) -> Option<i32> {
    let ups = match u {
        enums::Updates::Updates(u) => &u.updates,
        enums::Updates::Combined(u) => &u.updates,
        enums::Updates::UpdateShortSentMessage(u) => return Some(u.id),
        _ => return None,
    };
    ups.iter().find_map(|u| match u {
        enums::Update::MessageId(m) if m.random_id == rid => Some(m.id),
        _ => None,
    })
}

#[async_trait]
impl Remote for Vault {
    async fn history(&self, min_id: i32, before: i32) -> RResult<Vec<RemoteMsg>> {
        let r = self
            .tg
            .call(&f::messages::GetHistory {
                peer: self.peer(),
                offset_id: before,
                offset_date: 0,
                add_offset: 0,
                limit: 100,
                max_id: 0,
                min_id,
                hash: 0,
            })
            .await
            .map_err(err)?;
        Ok(list(r).into_iter().map(|m| self.convert(m)).collect())
    }

    async fn send_text(&self, text: &str, random_id: i64) -> RResult<()> {
        let req = f::messages::SendMessage {
            no_webpage: true,
            silent: true,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: self.peer(),
            reply_to: None,
            message: text.into(),
            random_id,
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: None,
        };
        self.tg.call(&req).await.map(|_| ()).map_err(err)
    }

    async fn save_part(&self, file_id: i64, file_part: i32, total: i32, big: bool, bytes: Vec<u8>) -> RResult<()> {
        let home = self.tg.home();
        let ok = if big {
            self.tg.bulk(home, &f::upload::SaveBigFilePart { file_id, file_part, file_total_parts: total, bytes }).await
        } else {
            self.tg.bulk(home, &f::upload::SaveFilePart { file_id, file_part, bytes }).await
        };
        if ok.map_err(err)? { Ok(()) } else { Err(RemoteErr::Net("saveFilePart".into())) }
    }

    async fn send_file(&self, up: &Uploaded, caption: &str, thumb: Option<Vec<u8>>, random_id: i64) -> RResult<i32> {
        let media = self.uploaded(up, thumb).await?;
        // If the response has no ID, treat it as sent; the next sync will see the message.
        self.send_media(media, caption, random_id).await?.ok_or(RemoteErr::Duplicate)
    }

    async fn stage(&self, up: &Uploaded, thumb: Option<Vec<u8>>) -> RResult<Staged> {
        let media = self.uploaded(up, thumb).await?;
        let req = f::messages::UploadMedia { business_connection_id: None, peer: self.peer(), media };
        staged(self.tg.call(&req).await.map_err(err)?).ok_or_else(|| RemoteErr::Other("uploadMedia".into()))
    }

    async fn send_group(&self, items: &[Outgoing]) -> RResult<Vec<Option<i32>>> {
        // A group needs at least two messages.
        if let [one] = items {
            return Ok(vec![self.send_media(document(&one.media), &one.caption, one.random_id).await?]);
        }
        let req = f::messages::SendMultiMedia {
            silent: true,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: self.peer(),
            reply_to: None,
            multi_media: items
                .iter()
                .map(|x| {
                    let (media, message) = (document(&x.media), x.caption.clone());
                    types::InputSingleMedia { media, random_id: x.random_id, message, entities: None }.into()
                })
                .collect(),
            schedule_date: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
        };
        let r = self.tg.call(&req).await.map_err(err)?;
        Ok(items.iter().map(|x| new_id(&r, x.random_id)).collect())
    }

    async fn read(&self, msg: i32, offset: u64) -> RResult<Vec<u8>> {
        self.get(msg, offset, WIRE_CHUNK as u32, false).await?.ok_or(RemoteErr::NotFound)
    }
    async fn read_at(&self, msg: i32, offset: u64, len: u32) -> RResult<Vec<u8>> {
        self.get(msg, offset, len, false).await?.ok_or(RemoteErr::NotFound)
    }
    async fn thumb(&self, msg: i32) -> RResult<Option<Vec<u8>>> {
        self.get(msg, 0, WIRE_CHUNK as u32, true).await
    }

    async fn delete(&self, msgs: &[i32]) -> RResult<()> {
        let r = self.tg.call(&f::channels::DeleteMessages { channel: self.channel(), id: msgs.to_vec() }).await;
        r.map(|_| ()).map_err(err)
    }
    fn max_parts(&self) -> u32 {
        self.max_parts
    }
    async fn logout(&self) {
        self.tg.logout().await;
    }

    async fn refer(&self, msgs: &[i32]) -> RResult<Vec<Option<Staged>>> {
        let id = msgs.iter().map(|m| types::InputMessageId { id: *m }.into()).collect();
        let r = self.tg.call(&f::channels::GetMessages { channel: self.channel(), id }).await.map_err(err)?;
        let mut found: HashMap<i32, Staged> = list(r)
            .into_iter()
            .filter_map(|m| match m {
                enums::Message::Message(m) => Some((m.id, staged(m.media?)?)),
                _ => None,
            })
            .collect();
        Ok(msgs.iter().map(|m| found.remove(m)).collect())
    }
    async fn new_channel(&self, title: &str, about: &str) -> RResult<Chan> {
        Self::make(&self.tg, title, about).await
    }
    fn channel(&self, chan: Chan) -> Arc<dyn Remote> {
        Arc::new(Self::known(self.tg.clone(), chan, self.max_parts))
    }
    async fn invite(&self, until: i64, ask: bool) -> RResult<String> {
        let req = f::messages::ExportChatInvite {
            legacy_revoke_permanent: false,
            request_needed: ask,
            peer: self.peer(),
            expire_date: (until > 0).then_some(until as i32),
            usage_limit: None,
            title: None,
            subscription_pricing: None,
        };
        match self.tg.call(&req).await.map_err(err)? {
            enums::ExportedChatInvite::ChatInviteExported(i) => Ok(i.link),
            _ => Err(RemoteErr::Other("exportChatInvite".into())),
        }
    }
    async fn join(&self, hash: &str) -> RResult<Joined> {
        let gone = || RemoteErr::Other("INVITE_HASH_INVALID".into());
        let check = f::messages::CheckChatInvite { hash: hash.into() };
        match self.tg.call(&check).await.map_err(err)? {
            enums::ChatInvite::Already(a) => {
                let (chan, title) = channel_of(a.chat).ok_or_else(gone)?;
                return Ok(Joined::In { chan, title });
            }
            // Only channels are shares; do not walk into somebody's group by accident.
            enums::ChatInvite::Invite(i) if !i.broadcast => return Err(gone()),
            _ => {}
        }
        match self.tg.call(&f::messages::ImportChatInvite { hash: hash.into() }).await {
            Ok(enums::messages::ChatInviteJoinResult::Ok(r)) => {
                let (chan, title) = first_channel(r.updates).ok_or_else(|| RemoteErr::Net("importChatInvite".into()))?;
                Ok(Joined::In { chan, title })
            }
            Ok(_) => Err(gone()),
            Err(e) if e.is("INVITE_REQUEST_SENT") => Ok(Joined::Waiting),
            // The answer to an earlier attempt got lost: asking again finds the channel.
            Err(e) if e.is("USER_ALREADY_PARTICIPANT") => Err(RemoteErr::Net(e.to_string())),
            Err(e) => Err(err(e)),
        }
    }
    async fn destroy(&self) -> RResult<()> {
        // The vault must survive any mistake above, so look at the channel itself first.
        let about = Self::about(&self.tg, self.id, self.hash).await?.unwrap_or_default();
        if !about.contains(SHARE_MARK) || about.contains(MARK) {
            let s = nex_core::lang::t("Mô tả kênh đã bị sửa. Hãy tự xoá kênh này trong Telegram.", "The channel's description was changed. Delete this channel in Telegram yourself.");
            return Err(RemoteErr::Other(s.into()));
        }
        self.tg.call(&f::channels::DeleteChannel { channel: self.channel() }).await.map(|_| ()).map_err(err)
    }
    async fn leave(&self) -> RResult<()> {
        self.tg.call(&f::channels::LeaveChannel { channel: self.channel() }).await.map(|_| ()).map_err(err)
    }
}
