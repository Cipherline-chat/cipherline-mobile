//! DEV ONLY (perf lane F): FFI for `cl_sync::dev_seed_media` (seeded channel history and real encrypted media in the SEPARATE demo database;
//! both refuse an account database). The iOS DEV hooks call these; nothing in a normal run does.
use super::*;

/// An encoded picture (JPEG / PNG bytes) for the DEV media seeder.
#[derive(uniffi::Record)]
pub struct DevSeedPictureFfi {
    pub bytes: Vec<u8>,
    pub mime: String,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn pic(p: DevSeedPictureFfi) -> cl_sync::dev_seed_media::SeedPicture {
    cl_sync::dev_seed_media::SeedPicture { bytes: p.bytes, mime: p.mime }
}

#[uniffi::export]
impl ClEngine {
    /// DEV ONLY: `rows` local text messages in a server channel (ids `<channel>-t<n>`).
    pub fn dev_seed_channel_rows(&self, channel_id: String, rows: u32) -> Result<(), ClError> {
        Ok(self.engine.dev_seed_channel_rows(&channel_id, rows, now())?)
    }

    /// DEV ONLY: pictures in a chat, profile pictures for `avatar_users`, and server `server_id`'s icon, all stored encrypted like received media.
    pub fn dev_seed_media(&self, conversation_id: String, pictures: Vec<DevSeedPictureFfi>, avatar_users: Vec<String>, avatars: Vec<DevSeedPictureFfi>,
                          server_id: String, icon: Option<DevSeedPictureFfi>) -> Result<(), ClError> {
        Ok(self.engine.dev_seed_media(&conversation_id, pictures.into_iter().map(pic).collect(), avatar_users, avatars.into_iter().map(pic).collect(),
                                      &server_id, icon.map(pic), now())?)
    }
}
