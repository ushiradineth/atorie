{
  description = "Atorie development shell: Rust (host and Windows cross), Node";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, rust-overlay, ... }:
    let
      systems = [ "aarch64-darwin" "x86_64-darwin" "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system:
        f (import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        }));
    in
    {
      devShells = forAll (pkgs:
        let
          rust = pkgs.rust-bin.stable.latest.default.override {
            extensions = [ "clippy" "rustfmt" "rust-src" ];
            targets = [ "x86_64-pc-windows-gnu" ];
          };
          # The mingw compiler is referenced by path only. Its `cc` and `gcc` are not put on
          # PATH, because the host `cc` must stay the default toolchain: a gcc there breaks
          # panic unwinding in `cargo test` on macOS.
          mingw = pkgs.pkgsCross.mingwW64.stdenv.cc;
          # Rust's windows-gnu std links -lpthread, which the mingw runtime lacks
          pthreads = pkgs.pkgsCross.mingwW64.windows.pthreads;
          browsers = pkgs.playwright-driver.browsers.override {
            withFirefox = false;
            withWebkit = false;
            withFfmpeg = false;
            withChromium = false;
            withChromiumHeadlessShell = true;
          };
        in
        {
          default = pkgs.mkShell {
            # prefixed x86_64-w64-mingw32-* tools only (dlltool for the windows-sys crates);
            # no unprefixed ld, ar or cc, so the macOS toolchain is unchanged
            packages = [ rust pkgs.nodejs_24 mingw.bintools browsers ];
            CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = "${mingw}/bin/x86_64-w64-mingw32-gcc";
            CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = "-L native=${pthreads}/lib";
            shellHook = ''
              if [ -z "''${CHROME:-}" ]; then
                export CHROME="$(${pkgs.findutils}/bin/find -L ${browsers} -type f -name chrome-headless-shell -print -quit)"
              fi
              echo "atorie shell: $(rustc --version), node $(node --version)"
            '';
          };
        });
    };
}
