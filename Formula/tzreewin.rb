# SPDX-License-Identifier: GPL-3.0-or-later
class Tzreewin < Formula
  desc "Keyboard-driven file manager, clean-room reimplementation of ZTreeWin"
  homepage "https://broedschroed.github.io/TZreeWin/"
  url "https://github.com/broedschroed/TZreeWin/archive/refs/tags/v0.16.1.tar.gz"
  sha256 "641e52ab5696173847b61b47d4ecbdc375378452c792cfad36bfc55a059bb14a"
  license "GPL-3.0-or-later"
  head "https://github.com/broedschroed/TZreeWin.git", branch: "main"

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
