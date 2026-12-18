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
trap 'exit 1' INT TERM HUP
# A conversion with "soffice --convert-to" keeps the table of contents as it
# was saved, page numbers included; so LibreOffice is driven from Python. The
# source is not written.
/usr/bin/python3 -I - "$profile" TZreeWin-Handbuch.fodt TZreeWin-Handbuch.pdf <<'PYTHON'
import os
import shutil
import signal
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


# So that "finally" runs when the script is stopped.
for number in (signal.SIGTERM, signal.SIGHUP):
    signal.signal(number, lambda *_: sys.exit(1))

# Exported beside the target and moved there when complete.
part = "%s.tmp%d" % (target, os.getpid())
# LibreOffice works on a copy: a stopped run would leave its lock file next to
# the source, and the source may be open in Writer.
copy = shutil.copy(source, profile)

# A group of its own: "soffice" is a shell script, and the office it starts
# has to be stopped with it.
office = subprocess.Popen(
    ["soffice", "-env:UserInstallation=" + url(profile), "--headless",
     "--accept=pipe,name=%s;urp" % pipe],
    stdout=subprocess.DEVNULL, start_new_session=True,
    env=dict(os.environ, TMPDIR=profile))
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
        url(copy), "_blank", 0, properties(Hidden=True))
    if document is None:
        sys.exit("cannot read " + source)
    # Twice: a table of contents that grows moves the pages behind it.
    indexes = document.getDocumentIndexes()
    for _ in range(2):
        for i in range(indexes.getCount()):
            indexes.getByIndex(i).update()
    # The bookmarks of the source (ctx-...) become named destinations of the
    # PDF, where F1 jumps to; the headings become the bookmarks of the viewer.
    # A title and a tagged PDF, for the viewer's title bar and screen readers.
    document.getDocumentProperties().Title = "TZreeWin-Handbuch"
    options = properties(ExportBookmarksToPDFDestination=True,
                         ExportBookmarks=True, UseTaggedPDF=True,
                         DisplayPDFDocumentTitle=True)
    document.storeToURL(url(part), properties(
        FilterName="writer_pdf_Export",
        FilterData=uno.Any("[]com.sun.star.beans.PropertyValue", options)))
    document.close(True)
    os.replace(part, target)
    try:
        desktop.terminate()
    except Exception:
        pass  # The bridge may go away before it answers.
    office.wait(timeout=60)
finally:
    # Even if the script "soffice" has ended, its office may still run.
    try:
        os.killpg(office.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    office.wait()
    if os.path.exists(part):
        os.remove(part)
PYTHON
