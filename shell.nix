{ pkgs ? import <nixpkgs> {} }: pkgs.mkShell rec {
  packages = with pkgs; [
    clang
    llvmPackages.bintools
    rustup
    cargo-tarpaulin
  ];
}
