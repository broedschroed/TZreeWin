#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Makes the PDF of the manual from its Writer source. The PDF is committed and
# built into the program: run this after editing the source, then install.
# Needs LibreOffice and its Python bridge (Debian: python3-uno).
set -eu
cd "$(dirname "$0")/../docs/handbuch"
# Its own profile, so an open LibreOffice does not get in the way.
profile=$(mktemp -d)
trap 'rm -rf "$profile"' EXIT
# A conversion with "soffice --convert-to" keeps the table of contents as it
# was saved, page numbers included; so LibreOffice is driven from Python. The
# source is not written.
/usr/bin/python3 -I - "$profile" TZreeWin-Handbuch.fodt TZreeWin-Handbuch.pdf <<'PYTHON'
import os
import subprocess
import sys
import time

import uno
from com.sun.star.beans import PropertyValue

profile, source, target = sys.argv[1:]
pipe = "tzreewin-handbuch-%d" % os.getpid()


def properties(**values):
    return tuple(PropertyValue(Name=n, Value=v) for n, v in values.items())


def url(path):
    return uno.systemPathToFileUrl(os.path.abspath(path))


office = subprocess.Popen(
    ["soffice", "-env:UserInstallation=" + url(profile), "--headless",
     "--accept=pipe,name=%s;urp" % pipe],
    stdout=subprocess.DEVNULL)
try:
    local = uno.getComponentContext()
    resolver = local.ServiceManager.createInstanceWithContext(
        "com.sun.star.bridge.UnoUrlResolver", local)
    for attempt in range(300):
        try:
            context = resolver.resolve(
                "uno:pipe,name=%s;urp;StarOffice.ComponentContext" % pipe)
            break
        except Exception:
            if office.poll() is not None or attempt == 299:
                sys.exit("LibreOffice did not start")
            time.sleep(0.1)
    desktop = context.ServiceManager.createInstanceWithContext(
        "com.sun.star.frame.Desktop", context)
    document = desktop.loadComponentFromURL(
        url(source), "_blank", 0, properties(Hidden=True))
    if document is None:
        sys.exit("cannot read " + source)
    # Twice: a table of contents that grows moves the pages behind it.
    indexes = document.getDocumentIndexes()
    for _ in range(2):
        for i in range(indexes.getCount()):
            indexes.getByIndex(i).update()
    # The bookmarks of the source (ctx-...) become named destinations of the
    # PDF, where F1 jumps to; the headings become the bookmarks of the viewer.
    options = properties(ExportBookmarksToPDFDestination=True,
                         ExportBookmarks=True)
    document.storeToURL(url(target), properties(
        FilterName="writer_pdf_Export",
        FilterData=uno.Any("[]com.sun.star.beans.PropertyValue", options)))
    document.close(True)
    try:
        desktop.terminate()
    except Exception:
        pass  # The bridge may go away before it answers.
    office.wait(timeout=60)
finally:
    if office.poll() is None:
        office.kill()
PYTHON
