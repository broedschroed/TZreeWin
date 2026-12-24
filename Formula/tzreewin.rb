# SPDX-License-Identifier: GPL-3.0-or-later
class Tzreewin < Formula
  desc "Keyboard-driven file manager, clean-room reimplementation of ZTreeWin"
  homepage "https://broedschroed.github.io/TZreeWin/"
  url "https://github.com/broedschroed/TZreeWin/archive/refs/tags/v0.15.2.tar.gz"
  sha256 "c79c56df260d78ea9681988e401453c178ea836f52b9d56412a361ba1d05ec79"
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
