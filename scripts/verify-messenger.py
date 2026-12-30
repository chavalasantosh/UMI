"""Exercise two sessions, all provider directions, blocking, and application restart."""
import os,json,tempfile,subprocess,uuid,time,secrets
from contextlib import contextmanager
from urllib.request import build_opener, ProxyHandler, Request
from urllib.error import HTTPError
from pathlib import Path

@contextmanager
def launch(folder):
    p=subprocess.Popen(['target/debug/messenger'+('.exe' if os.name=='nt' else '')],env=dict(os.environ,UMI_MESSENGER_DIR=folder,UMI_NO_BROWSER='1'),stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    try:
        url=p.stdout.readline().strip()
        assert url.startswith('http://127.0.0.1:')
        yield url
    finally:
        p.communicate('\n',timeout=12)
        assert p.returncode==0

def call(token,op,code=200,**fields):
    base,secret=url.split('#')
    req=Request(base+'api',json.dumps(dict(op=op,**fields)).encode(),headers={'content-type':'application/json','x-umi-launch':secret,'x-umi-session':token})
    try:
        with build_opener(ProxyHandler({})).open(req,timeout=30) as response:
            assert code==200,op
            return json.load(response)
    except HTTPError as e:
        assert e.code==code,(op,code,e.code)
        return None

def wait_for(user,peer,text,status):
    for _ in range(50):
        data=call(user,'sync',peer=peer)
        if any(m['text']==text and m['status']==status for m in data['messages']):return data
        time.sleep(.12)
    raise AssertionError(status)

if __name__=='__main__':
    with tempfile.TemporaryDirectory() as folder:
        users=['arya@orbit','dev@harbor','lina@meadow','maya@orbit']
        pw=secrets.token_urlsafe(20)
        with launch(folder) as url:
            call('','sync',401)
            tokens=[call('','signup',address=a,password=pw,name=a.split('@')[0].title(),listed=i!=3)['session'] for i,a in enumerate(users)]
            a,b,c,d=tokens
            call('','login',401,address=users[0],password='wrong password')
            call('','signup',409,address=users[0],password=pw,name='Other')
            assert len(call(a,'find',q=''))==2
            assert len(call(a,'find',q=users[3]))==1
            for i,j in [(0,1),(1,2),(2,0),(0,3)]:
                call(tokens[i],'request',peer=users[j])
                call(tokens[i],'send',403,peer=users[j],id='early',text='test')
                call(tokens[j],'accept',peer=users[i])
                for f,t in [(i,j),(j,i)]:
                    text=f'Hello {f} to {t} నమస్తే'
                    event=dict(peer=users[t],text=text,id=str(uuid.uuid4()))
                    call(tokens[f],'send',**event)
                    call(tokens[f],'send',**event)
                    call(tokens[f],'send',409,**dict(event,text='different'))
                    received=wait_for(tokens[t],users[f],text,'Received')
                    assert len([m for m in received['messages'] if m['text']==text])==1
                    wait_for(tokens[f],users[t],text,'Accepted')
            assert not call(c,'sync',peer=users[3])['messages']
            assert not call(c,'search',q='0 to 1')
            msg=call(a,'sync',peer=users[1])['messages'][0]
            call(a,'star',row=msg['row'])
            assert len(call(a,'search',q='Hello',star=True))==1
            call(a,'pin',peer=users[1])
            call(a,'draft',peer=users[1],text='Saved draft')
            call(b,'logout')
            call(b,'sync',401)
            call(a,'send',peer=users[1],id='offline',text='Sent before restart')
            wait_for(a,users[1],'Sent before restart','Pending')
            call(a,'draft',peer=users[1],text='Saved draft')
        with launch(folder) as url:
            call(a,'sync',401)
            a,b=[call('','login',address=user,password=pw)['session'] for user in users[:2]]
            before=call(a,'sync',peer=users[1])
            assert before['contacts'][0]['draft']=='Saved draft' and before['contacts'][0]['pinned']
            assert len(call(a,'search',q='',star=True))==1
            wait_for(b,users[0],'Sent before restart','Received')
            wait_for(a,users[1],'Sent before restart','Accepted')
            call(b,'block',peer=users[0])
            call(a,'send',403,peer=users[1],id='blocked',text='Blocked')
            call(a,'request',403,peer=users[1])
            call(b,'unblock',peer=users[0])
            call(a,'send',403,peer=users[1],id='stillblocked',text='No consent yet')
            call(a,'logout_all')
            call(a,'sync',401)
        assert all(pw.encode() not in p.read_bytes() for p in Path(folder).rglob('*.sqlite'))
        print('Passed: four accounts, three namespaces, eight directions, deduplication, visibility, consent, blocking, pins, stars, drafts, offline restart, receipts and session invalidation.')
