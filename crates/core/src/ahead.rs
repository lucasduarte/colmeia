//! Threads só para a conversa com os navegadores. Uma aba que o navegador abre sozinho não espera pelo app: se ele estivesse
//! ocupado gravando ou compactando, chegaria atrasado, e o site veria a identidade do computador.

use std::{future::Future, sync::LazyLock};
use tokio::{runtime::{Builder, Runtime}, task::JoinHandle};

static AHEAD: LazyLock<Runtime> = LazyLock::new(|| {
    Builder::new_multi_thread()
        .worker_threads(4)
        .thread_name("navegadores")
        .enable_all()
        .build()
        .expect("iniciar a fila dos navegadores")
});

/// Só para trabalho curto: o que demora aqui atrasa a identidade de uma aba nova.
pub fn spawn<F>(work: F) -> JoinHandle<F::Output>
where
    F: Future<Output: Send> + Send + 'static,
{
    AHEAD.spawn(work)
}
