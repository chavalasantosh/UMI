"""Run with python scripts/federation_test.py after cargo build --bins --locked."""
from contextlib import contextmanager
from pathlib import Path
import os, subprocess, tempfile, runpy, sqlite3, secrets, uuid
api=runpy.run_path(str(Path(__file__).with_name('verify-messenger.py')))
domains=['orbit','harbor','meadow']
users=['arya@orbit','dev@harbor','lina@meadow']
@contextmanager
def run(root):
    p=subprocess.Popen(['target/debug/federation'+('.exe' if os.name=='nt' else '')],
        env=dict(os.environ,UMI_NO_BROWSER='1',UMI_FEDERATION_DIR=root),
        stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    try:
        assert 'Separate providers' in p.stdout.readline()
        urls=dict(p.stdout.readline().strip().split() for _ in domains)
        assert set(urls)==set(domains)
        assert 'Commands' in p.stdout.readline()
        def command(cmd):
            print(cmd,file=p.stdin,flush=True)
            key,value=p.stdout.readline().strip().split()
            assert key==cmd.split()[1]
            if cmd.startswith('start'):
                assert value.startswith('http://127.0.0.1:')
                urls[key]=value
            else: assert value=='stopped'
        yield urls,command
    finally:
        p.communicate('quit\n',timeout=20)
        assert p.returncode==0

def check(root):
    pw=secrets.token_urlsafe(24)
    tokens=['']*3
    def call(idx,op,code=200,**kw):
        api['call'].__globals__['url']=urls[domains[idx]]
        return api['call'](tokens[idx],op,code,**kw)
    def login(idx,op='login'):
        tokens[idx]=call(idx,op,address=users[idx],name='Profile'+str(idx),listed=True,password=pw)['session']
    def state(i,j):
        return next((x['state'] for x in call(i,'sync')['contacts'] if x['address']==users[j]),None)
    def send(i,j,text):
        call(i,'send',peer=users[j],id=str(uuid.uuid4()),text=text)
    def wait(i,j,text,status):
        api['call'].__globals__['url']=urls[domains[i]]
        data=api['wait_for'](tokens[i],users[j],text,status)
        assert sum(m['text']==text for m in data['messages'])==1
    with run(root) as (urls,cmd):
        for i in range(3):login(i,'signup')
        call(1,'signup',400,address='invalid@orbit',password=pw,name='Wrong provider')
        assert not call(0,'find',q='Profile1')
        assert call(0,'find',q=users[1])[0]['name']=='dev'
        old=tokens[1]
        tokens[1]=tokens[0]
        call(1,'sync',401)
        tokens[1]=old
        for i,j in [(0,1),(1,2),(2,0)]:
            call(i,'request',peer=users[j])
            assert state(j,i)=='incoming'
            call(i,'send',403,id='early',peer=users[j],text='No consent')
            call(j,'accept',peer=users[i])
            assert state(i,j)==state(j,i)=='connected'
            for f,t in [(i,j),(j,i)]:
                msg='నమస్తే '+str(f)+str(t)
                send(f,t,msg)
                wait(t,f,msg,'Received')
                wait(f,t,msg,'Accepted')
        cmd('stop harbor')
        send(0,1,'offline')
        wait(0,1,'offline','Pending')
        send(0,2,'unaffected')
        wait(2,0,'unaffected','Received')
        cmd('start harbor')
        call(1,'sync',401)
        login(1)
        wait(1,0,'offline','Received')
        wait(0,1,'offline','Accepted')
        call(1,'block',peer=users[0])
        assert state(0,1)=='closed'
        call(0,'request',peer=users[1])
        assert state(1,0)=='blocked'
        call(0,'send',403,id='blocked',peer=users[1],text='blocked')
        call(1,'unblock',peer=users[0])
        call(0,'remove',peer=users[1])
        call(0,'request',peer=users[1])
        assert state(1,0)=='incoming'
        call(1,'accept',peer=users[0])
        assert state(0,1)=='connected'
    for i,d in enumerate(domains):
        with sqlite3.connect(Path(root)/d/'messenger.sqlite') as db:
            assert db.execute("SELECT address FROM people").fetchall()==[(users[i],)]
            assert db.execute("SELECT DISTINCT owner FROM messages").fetchall()==[(users[i],)]
            if i==2:
                db.execute("INSERT INTO interrupted VALUES(?,?,?)",(users[2],users[0],"blocked"))
        db.close()
    with run(root) as (urls,cmd):
        for i in range(3):login(i)
        assert state(2,0)=='blocked' and state(0,2)=='closed'
        wait(1,0,'offline','Received')
        send(1,0,'restarted')
        wait(0,1,'restarted','Received')
    print('PASS: 3 isolated account stores, 6 directions, request and acceptance, session boundaries, provider outage, unaffected route, single offline delivery, block, fresh consent, restart and interrupted block recovery.')
if __name__=='__main__':
    with tempfile.TemporaryDirectory() as folder:check(folder)
