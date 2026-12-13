#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Makes the PDF of the manual from its Writer source. The PDF is committed and
# built into the program: run this after editing the source, then install.
set -eu
cd "$(dirname "$0")/../docs/handbuch"
# Its own profile, so an open LibreOffice does not get in the way.
profile=$(mktemp -d)
trap 'rm -rf "$profile"' EXIT
soffice "-env:UserInstallation=file://$profile" --headless \
    --convert-to pdf TZreeWin-Handbuch.fodt >/dev/null
