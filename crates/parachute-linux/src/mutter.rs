//! Keyboard input on GNOME (Wayland or X11) through Mutter's RemoteDesktop
//! D-Bus API, the same one gnome-remote-desktop uses. No extra permissions.
use anyhow::{Context, Result};
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Proxy};

pub struct MutterKeys {
    session: Proxy<'static>,
}

/// How long Mutter may take to answer.
const ANSWER: std::time::Duration = std::time::Duration::from_secs(3);

impl MutterKeys {
    pub async fn open() -> Result<Self> {
        tokio::time::timeout(ANSWER, Self::start())
            .await
            .context("no answer from Mutter")?
    }

    async fn start() -> Result<Self> {
        let conn = Connection::session().await?;
        let rd = zbus::proxy::Builder::<Proxy>::new(&conn)
            .destination("org.gnome.Mutter.RemoteDesktop")?
            .path("/org/gnome/Mutter/RemoteDesktop")?
            .interface("org.gnome.Mutter.RemoteDesktop")?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        let path: OwnedObjectPath = rd
            .call("CreateSession", &())
            .await
            .context("Mutter RemoteDesktop not available (not a GNOME session?)")?;
        let session = zbus::proxy::Builder::<Proxy>::new(&conn)
            .destination("org.gnome.Mutter.RemoteDesktop")?
            .path(path)?
            .interface("org.gnome.Mutter.RemoteDesktop.Session")?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        let _: () = session
            .call("Start", &())
            .await
            .context("could not start the remote desktop session")?;
        Ok(Self { session })
    }

    /// `code` is a Linux evdev key code (same numbers uinput uses).
    pub async fn key(&self, code: u16, down: bool) -> Result<()> {
        let event = (u32::from(code), down);
        let sent = self.session.call::<_, _, ()>("NotifyKeyboardKeycode", &event);
        tokio::time::timeout(ANSWER, sent)
            .await
            .context("no answer from Mutter")??;
        Ok(())
    }

    pub async fn stop(&self) {
        let _: Result<(), _> = self.session.call("Stop", &()).await;
    }
}
