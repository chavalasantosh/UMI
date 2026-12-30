"""Two real lab launches with an isolated archive."""
from contextlib import contextmanager
import os, secrets, subprocess, tempfile
from pathlib import Path
from playwright.sync_api import sync_playwright, expect

@contextmanager
def lab(browser, folder):
    exe = "target/debug/lab" + (".exe" if os.name == "nt" else "")
    child = subprocess.Popen([exe], env=dict(os.environ, UMI_ARCHIVE_DIR=folder),
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    page = browser.new_page()
    try:
        url = child.stdout.readline().strip()
        assert url.startswith("http://127.0.0.1:")
        page.goto(url)
        assert page.request.post(url.split('#')[0]+'archive', data={'action':'list'}).status == 403
        yield page
    finally:
        page.close()
        child.communicate('\n', timeout=10)
        assert child.returncode == 0

def verify(browser, folder):
    password = secrets.token_urlsafe(18)
    replacement = secrets.token_urlsafe(18)
    marker = "Did the saved chat survive the restart?"
    with lab(browser,folder) as page:
        left,right=page.locator("article").all()
        for box in (left,right):
            box.locator('.grant').check()
            expect(box.locator('.grant')).to_be_enabled()
        left.locator('input[type=text]').fill(marker)
        left.locator('form button').click()
        expect(left.locator('.bubble')).to_contain_text('Acknowledged')
        right.locator('input[type=text]').fill('Yes, both messages are here.')
        right.locator('form button').click()
        expect(right.locator('.bubble').last).to_contain_text('Acknowledged')
        assert not list(Path(folder).glob('*sqlite'))
        page.click('#saved')
        page.select_option('#days','30')
        page.fill('#secret',password)
        page.fill('#confirmPass',password)
        page.click('#storeCopy')
        expect(page.locator('#feedback')).to_have_text('Encrypted copy saved.',timeout=20000)
        expect(page.locator('#secret')).to_have_value('')
    raw=(Path(folder)/'archive-v1.sqlite').read_bytes()
    assert marker.encode() not in raw and password.encode() not in raw
    with lab(browser,folder) as page:
        page.click('#saved')
        expect(page.locator('#snap option')).to_have_count(2)
        page.select_option('#snap',index=1)
        page.fill('#secret','wrong password')
        page.click('#readCopy')
        expect(page.locator('#feedback')).to_contain_text('Cannot unlock',timeout=20000)
        expect(page.locator('#results')).to_be_empty()
        page.fill('#secret',password)
        page.click('#readCopy')
        expect(page.locator('#results section')).to_have_count(2,timeout=20000)
        page.fill('#query','saved')
        expect(page.locator('#results section')).to_have_count(1)
        expect(page.locator('#results')).to_contain_text(marker)
        page.select_option('#viewSide',index=1)
        expect(page.locator('#results')).to_contain_text('Received')
        page.fill('#query','')
        page.screenshot(path='docs/archive.png')
        page.click('#lock')
        expect(page.locator('#results')).to_be_empty()
        page.fill('#secret',password)
        page.click('#rotate')
        page.fill('#replacement',replacement)
        page.fill('#confirmPass',replacement)
        page.click('#rotate')
        expect(page.locator('#feedback')).to_have_text('Password changed.',timeout=20000)
        page.fill('#secret',password)
        page.click('#readCopy')
        expect(page.locator('#feedback')).to_contain_text('Cannot unlock',timeout=20000)
        page.fill('#secret',replacement)
        page.click('#readCopy')
        expect(page.locator('#results')).to_contain_text(marker,timeout=20000)
        page.fill('#secret',replacement)
        page.once("dialog",lambda dialog:dialog.accept())
        page.click('#erase')
        expect(page.locator('#feedback')).to_have_text('Saved copy deleted.',timeout=20000)
        expect(page.locator('#snap option')).to_have_count(1)
        page.click('#closeVault')
        expect(page.locator('.bubble')).to_have_count(0)
        for width in [390,1280]:
            page.set_viewport_size(dict(width=width,height=850))
            page.click('#saved')
            assert page.evaluate('document.querySelector("#vault").scrollWidth<=document.querySelector("#vault").clientWidth')
            page.click('#closeVault')

with tempfile.TemporaryDirectory() as folder, sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get('LAB_BROWSER'))
    verify(browser,folder)
    browser.close()
print("Archive restart, search, lock, password change and deletion passed.")
