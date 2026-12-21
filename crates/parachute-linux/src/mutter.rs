//! Keyboard input on GNOME (Wayland or X11) through Mutter's RemoteDesktop
//! D-Bus API, the same one gnome-remote-desktop uses. No extra permissions.
use anyhow::{Context, Result};
use zbus::zvariant::OwnedObjectPath;
use zbus::{Connection, Proxy};

pub struct MutterKeys {
    session: Proxy<'static>,
}

impl MutterKeys {
    pub async fn open() -> Result<Self> {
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
        let _: () = self
            .session
            .call("NotifyKeyboardKeycode", &(code as u32, down))
            .await?;
        Ok(())
    }

    pub async fn stop(&self) {
        let _: Result<(), _> = self.session.call("Stop", &()).await;
    }
}
