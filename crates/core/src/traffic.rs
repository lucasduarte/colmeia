//! Conta o tráfego de cada perfil, site por site, no encaminhador local.

use crate::sites;
use std::{
    collections::HashMap,
    io,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc, Mutex,
    },
    task::{ready, Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Default)]
pub struct Meter(Mutex<HashMap<String, Arc<Count>>>);

#[derive(Default)]
pub struct Count {
    up: AtomicU64,
    down: AtomicU64,
}

impl Meter {
    pub fn site(&self, host: &str) -> Arc<Count> {
        self.0.lock().unwrap().entry(sites::site_of(host)).or_default().clone()
    }

    /// O que passou desde a última vez: site, bytes enviados e recebidos.
    pub fn take(&self) -> Vec<(String, u64, u64)> {
        let all = self.0.lock().unwrap();
        all.iter().map(|(s, c)| (s.clone(), c.up.swap(0, Relaxed), c.down.swap(0, Relaxed))).filter(|(_, up, down)| up + down > 0).collect()
    }
}

/// Repassa os bytes e soma cada um na hora em que passa: uma conexão pode durar horas.
pub struct Counted<S> {
    pub inner: S,
    pub count: Option<Arc<Count>>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        ready!(Pin::new(&mut self.inner).poll_read(cx, buf))?;
        if let Some(c) = &self.count {
            c.down.fetch_add((buf.filled().len() - before) as u64, Relaxed);
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let n = ready!(Pin::new(&mut self.inner).poll_write(cx, data))?;
        if let Some(c) = &self.count {
            c.up.fetch_add(n as u64, Relaxed);
        }
        Poll::Ready(Ok(n))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
