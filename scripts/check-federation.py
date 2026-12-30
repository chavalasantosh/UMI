"""Chromium test of two separately running UMI browser applications."""
import os,tempfile
from playwright.sync_api import sync_playwright,expect
from federation_test import run
expect.set_options(timeout=20000)
with tempfile.TemporaryDirectory() as root, run(root) as (urls,command),sync_playwright() as pw:
    browser=pw.chromium.launch(executable_path=os.environ.get("LAB_BROWSER"))
    errors=[]
    def account(name,domain):
        page=browser.new_page(viewport=dict(width=1050,height=740))
        page.on('pageerror',lambda error:errors.append(str(error)))
        page.goto(urls[domain])
        expect(page.locator('#domain')).to_be_disabled()
        expect(page.locator('#domain')).to_have_value(domain)
        page.fill('#display',name)
        page.fill('#user',name.lower())
        page.fill('#pass','sample-password-24')
        page.click('#enter')
        expect(page.locator('#me')).to_contain_text(name)
        return page
    a=account('Santosh','orbit')
    b=account('Sanju','harbor')
    a.click('#new')
    a.fill('#lookup','sanju@harbor')
    a.click('[data-person="sanju@harbor"]')
    a.click('#request')
    b.click('[data-tab=requests]')
    b.click('[data-peer="santosh@orbit"]')
    b.click('[data-op=accept]')
    for page,other,msg in [(a,b,'Hello from Orbit!'),(b,a,'Received on Harbor. నమస్తే 👋')]:
        expect(page.locator('#write')).to_be_visible()
        page.click('[data-tab=chats]')
        page.fill('#body',msg)
        page.click('#send')
        expect(other.locator('#feed')).to_contain_text(msg)
        expect(page.locator('#feed')).to_contain_text('Delivered')
    b.screenshot(path='docs/federation.png')
    assert not errors,errors
    browser.close()
    print('PASS: Chromium, two separate origins, locked provider choice, full address request, consent, bidirectional Unicode text, delivery acknowledgements.')
