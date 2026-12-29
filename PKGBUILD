# Maintainer: sedi <badsedi123216@proton.me>
pkgname=raven-mirrors
pkgver=0.3.6
pkgrel=1
pkgdesc='Fast, verified mirror ranking for Arch Linux and BlackArch, written in safe Rust'
arch=('x86_64')
url='https://github.com/sedibad/raven-mirrors'
license=('MIT')
depends=('gcc-libs')
makedepends=('cargo')
options=('!lto')
source=("$pkgname-$pkgver.tar.gz::$url/archive/refs/tags/v$pkgver.tar.gz")
sha256sums=('0f241f7cc9b1ccc8ff05ae979f97131187e17917cc1a035c4c3b7c464db40d2a')

prepare() {
  cd "$pkgname-$pkgver"
  export RUSTUP_TOOLCHAIN=stable
  cargo fetch --locked --target "$(rustc -vV | sed -n 's/host: //p')"
}

build() {
  cd "$pkgname-$pkgver"
  export RUSTUP_TOOLCHAIN=stable
  export CARGO_TARGET_DIR=target
  cargo build --frozen --release
}

check() {
  cd "$pkgname-$pkgver"
  export RUSTUP_TOOLCHAIN=stable
  cargo test --frozen --release
}

package() {
  cd "$pkgname-$pkgver"
  install -Dm755 target/release/raven-mirrors "$pkgdir/usr/bin/raven-mirrors"
  install -Dm644 LICENSE "$pkgdir/usr/share/licenses/$pkgname/LICENSE"
  install -Dm644 README.md "$pkgdir/usr/share/doc/$pkgname/README.md"
  ./target/release/raven-mirrors completions bash | install -Dm644 /dev/stdin "$pkgdir/usr/share/bash-completion/completions/raven-mirrors"
  ./target/release/raven-mirrors completions zsh  | install -Dm644 /dev/stdin "$pkgdir/usr/share/zsh/site-functions/_raven-mirrors"
  ./target/release/raven-mirrors completions fish | install -Dm644 /dev/stdin "$pkgdir/usr/share/fish/vendor_completions.d/raven-mirrors.fish"
  ./target/release/raven-mirrors man | install -Dm644 /dev/stdin "$pkgdir/usr/share/man/man1/raven-mirrors.1"
}
