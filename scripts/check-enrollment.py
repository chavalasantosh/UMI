"""Launch an operator and gateway independently. Unapproved keys must fail."""
import os,subprocess,tempfile,secrets
from pathlib import Path
from federation_test import api
suffix='.exe' if os.name=='nt' else ''
bin_dir=Path('target/debug').resolve()
with tempfile.TemporaryDirectory() as root:
    relay=Path(root)/'relay'
    relay.mkdir()
    env=dict(os.environ,UMI_STORAGE='sqlite',UMI_AUDIENCE='messenger',UMI_NETWORK_PORT='0',UMI_NO_BROWSER='1')
    def provision(path):
        node=dict(env,UMI_NODE='orbit',UMI_MESSENGER_DIR=str(Path(root)/path))
        public=subprocess.check_output([bin_dir/('messenger'+suffix),'enroll'],env=node,text=True).strip()
        return node,public
    trusted,public=provision('registered')
    unknown,another=provision('untrusted')
    assert public!=another
    switch=bin_dir/('switch'+suffix)
    subprocess.run([switch,'approve','orbit',public],env=env,cwd=relay,check=True)
    relay_process=subprocess.Popen([switch,'serve'],env=env,cwd=relay,stdout=subprocess.PIPE,text=True)
    try:
        port=relay_process.stdout.readline().strip().split(':')[-1]
        for node,code in [(trusted,200),(unknown,403)]:
            node['UMI_NETWORK_PORT']=port
            app=subprocess.Popen([bin_dir/('messenger'+suffix)],env=node,stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
            try:
                api['call'].__globals__['url']=app.stdout.readline().strip()
                api['call']('','signup',code,address='alex@orbit',name='Alex',password=secrets.token_hex(14))
            finally:
                app.communicate('\n',timeout=12)
    finally:
        relay_process.terminate()
        relay_process.wait(timeout=8)
    print('PASS: manual public-key approval accepted the enrolled signer and rejected a second signer claiming the same namespace.')
