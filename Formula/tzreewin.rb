# SPDX-License-Identifier: GPL-3.0-or-later
class Tzreewin < Formula
  desc "Keyboard-driven file manager, clean-room reimplementation of ZTreeWin"
  homepage "https://broedschroed.github.io/TZreeWin/"
  url "https://github.com/broedschroed/TZreeWin/archive/refs/tags/v0.16.2.tar.gz"
  sha256 "c2c43accf8fb9834d3e32aac44fee37f00b27e0e215d0d4e1b35faada852a545"
  license "GPL-3.0-or-later"
  head "https://github.com/broedschroed/TZreeWin.git", branch: "main"

  depends_on "pkg-config" => :build
  depends_on "rust" => :build
  depends_on "gtk4"

  def install
    system "cargo", "install", *std_cargo_args(path: "crates/tzreewin")

    # macOS: wrap the binary in a minimal .app bundle so that TCC (privacy /
    # folder-access prompts) can track the app by CFBundleIdentifier rather
    # than by binary path. Without this, every Homebrew upgrade changes the
    # versioned Cellar path, which invalidates the stored TCC entry and
    # triggers the "allow access" dialog again.
    return unless OS.mac?

    bundle   = libexec/"TZreeWin.app"
    contents = bundle/"Contents"
    (contents/"MacOS").mkpath
    mv bin/"tzreewin", contents/"MacOS/TZreeWin"
    (contents/"Info.plist").write <<~XML
      <?xml version="1.0" encoding="UTF-8"?>
      <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
        "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
      <plist version="1.0">
      <dict>
        <key>CFBundleIdentifier</key><string>de.broed.TZreeWin</string>
        <key>CFBundleName</key><string>TZreeWin</string>
        <key>CFBundleExecutable</key><string>TZreeWin</string>
        <key>CFBundleVersion</key><string>#{version}</string>
        <key>CFBundleShortVersionString</key><string>#{version}</string>
        <key>CFBundlePackageType</key><string>APPL</string>
        <key>LSMinimumSystemVersion</key><string>12.0</string>
        <key>NSHighResolutionCapable</key><true/>
        <key>NSDocumentsFolderUsageDescription</key>
        <string>TZreeWin needs access to browse and manage your files.</string>
        <key>NSDesktopFolderUsageDescription</key>
        <string>TZreeWin needs access to browse and manage your files.</string>
        <key>NSDownloadsFolderUsageDescription</key>
        <string>TZreeWin needs access to browse and manage your files.</string>
      </dict>
      </plist>
    XML
    system "codesign", "--sign", "-", "--force", "--deep", bundle.to_s
    bin.install_symlink contents/"MacOS/TZreeWin" => "tzreewin"
  end

  test do
    assert_match "tzreewin", shell_output("#{bin}/tzreewin --version")
  end
end
