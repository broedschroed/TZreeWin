# SPDX-License-Identifier: GPL-3.0-or-later
class Tzreewin < Formula
  desc "Keyboard-driven file manager, clean-room reimplementation of ZTreeWin"
  homepage "https://broedschroed.github.io/TZreeWin/"
  url "https://github.com/broedschroed/TZreeWin/archive/refs/tags/v0.14.0.tar.gz"
  sha256 "485e99ad1c7bfee3edb872e110a3f7317c984bfdc4830e8db781f2f61eb309d5"
  license "GPL-3.0-or-later"
  head "https://github.com/broedschroed/TZreeWin.git", branch: "main"

  # v0.14.0 is Linux only. macOS support arrives in v0.15.0.
  # Until then, macOS users install from HEAD:
  #   brew install tzreewin --HEAD

  depends_on "pkg-config" => :build
  depends_on "rust" => :build
  depends_on "gtk4"

  def install
    system "cargo", "install", *std_cargo_args(path: "crates/tzreewin")
  end

  test do
    assert_match "tzreewin", shell_output("#{bin}/tzreewin --version")
  end
end
