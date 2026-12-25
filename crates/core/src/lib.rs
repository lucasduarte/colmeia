//! Núcleo da Colmeia: perfis de navegador isolados, sem dependência da interface.

// A `t!` chama o núcleo pelo nome, também daqui de dentro.
extern crate self as colmeia_core;
pub use colmeia_textos::t;

pub mod ahead;
pub mod ai;
pub mod api;
pub mod app;
pub mod automation;
pub mod avatar;
pub mod backup;
#[doc(hidden)]
pub mod bar;
pub mod bidi;
pub mod blocklist;
pub mod cdp;
pub mod console;
pub mod cookies;
pub mod daily;
pub mod desk;
pub mod direct;
pub mod eco;
pub mod engines;
pub mod extensions;
pub mod farewell;
pub mod fingerprint;
pub mod firefox;
pub mod games;
pub mod hide;
pub mod import;
pub mod kits;
pub mod lang;
pub mod layout;
pub mod links;
pub mod mcp;
pub mod model;
pub mod palette;
pub mod place;
pub mod plain;
pub mod plate;
pub mod proxy;
pub mod reach;
pub mod recorder;
pub mod records;
pub mod schedule;
pub mod secret;
pub mod session;
pub mod sheet;
pub mod sites;
pub mod sound;
pub mod store;
pub mod sync;
pub mod traffic;
pub mod vars;
pub mod vault;
pub mod wireguard;
pub mod zone;

/// `%USERPROFILE%\Colmeia`, ou o valor de COLMEIA_DADOS. Fica à vista, fora do AppData, para ser
/// fácil de achar e copiar.
pub fn data_dir() -> std::path::PathBuf {
    std::env::var_os("COLMEIA_DADOS").map(Into::into).unwrap_or_else(usual_data_dir)
}

pub fn usual_data_dir() -> std::path::PathBuf {
    std::path::Path::new(&std::env::var_os("USERPROFILE").expect("USERPROFILE sempre existe no Windows")).join("Colmeia")
}
