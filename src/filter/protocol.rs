use crate::cli::{Options, Protocol};
use crate::mirror::Mirror;

pub fn apply(mirrors: &mut Vec<Mirror>, options: &Options) {
    mirrors.retain(|m| {
        let wanted = |u: &url::Url| match u.scheme() {
            "https" => options.protocols.contains(&Protocol::Https),
            "http" => options.protocols.contains(&Protocol::Http),
            _ => false,
        };
        wanted(&m.url) && wanted(&m.test_url)
    });
}
