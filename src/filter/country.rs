use crate::cli::Options;
use crate::mirror::Mirror;

pub fn apply(mirrors: &mut Vec<Mirror>, options: &Options) {
    mirrors.retain(|m| options.allows_country(m.country.map(|c| c.code)));
}
