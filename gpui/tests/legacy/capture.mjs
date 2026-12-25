// Run from the project root with Node 22 after building the original recho.exe.
import {createServer,get} from 'node:http';
import {spawn} from 'node:child_process';
import {mkdir, mkdtemp, readFile, writeFile, rm} from 'node:fs/promises';
import {resolve,join,dirname} from 'node:path';
import {setTimeout as sleep} from 'node:timers/promises';
import assert from 'node:assert/strict';

const base=resolve('app/build/parity');
const dest=join(base,'legacy');
await mkdir(dest,{recursive:true});
const profile=await mkdtemp(join(base,'legacy-profile-'));
const app=spawn(resolve('app/build/debug/recho.exe'),[],{
  windowsHide:true,stdio:'ignore',
  env:{...process.env,RECHO_DATA_DIR:profile,RECHO_PROXY_PORT:'0',WEBVIEW2_USER_DATA_FOLDER:join(profile,'webview2'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--remote-debugging-port=0 --remote-debugging-address=127.0.0.1 --disable-background-networking'}
});
let ws;
const pending=new Map();let seq=0;
async function bind(){
  for(let i=0;i<120;i++){
    if(app.exitCode!==null)throw new Error('Recho exited early '+app.exitCode);
    await sleep(150);
    const port=Number.parseInt(await readFile(join(profile,'webview2','EBWebView','DevToolsActivePort'),'utf8').catch(()=>''));
    if(!port)continue;
    const targets=await fetch('http://127.0.0.1:'+port+'/json/list').then(r=>r.json()).catch(()=>[]);
    const target=targets.find(t=>t.type==='page'&&new URL(t.url).hostname==='recho.localhost');
    if(!target)continue;
    const url=new URL(target.webSocketDebuggerUrl);
    assert.equal(url.hostname,'127.0.0.1');
    assert.equal(Number(url.port),port);
    ws=new WebSocket(url);
    ws.onmessage=({data})=>{
      const {id,result,error}=JSON.parse(data);
      const cb=pending.get(id);if(!cb)return;
      pending.delete(id);error?cb.reject(Error(error.message)):cb.resolve(result);
    };
    await new Promise((resolve,reject)=>{ws.onopen=resolve;ws.onerror=reject;});
    return;
  }
  throw Error('The temporary Recho WebView was not ready');
}
function command(method,params={}){
  return new Promise((resolve,reject)=>{
    const id=++seq;
    const timer=setTimeout(()=>{pending.delete(id);reject(Error('Timed out '+method))},10000);
    pending.set(id,{resolve:value=>{clearTimeout(timer);resolve(value)},reject});
    ws.send(JSON.stringify({id,method,params}));
  });
}
async function run(expression){
  const {result,exceptionDetails}=await command('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
  if(exceptionDetails)throw Error(exceptionDetails.exception?.description??exceptionDetails.text);
  return result.value;
}
async function snap(name,expression=''){
  if(expression)await run('void('+expression+')');
  await sleep(330);
  const {data}=await command('Page.captureScreenshot',{format:'png',fromSurface:true});
  const png=Buffer.from(data,'base64');
  assert.deepEqual([png.readUInt32BE(16),png.readUInt32BE(20)],[1450,900]);
  await writeFile(join(dest,name+'.png'),png);
  console.log(name);
}

async function context(name,selector) {
  const xy=await run("(()=>{let a=[...document.querySelectorAll("+JSON.stringify(selector)+")].filter(b=>b.offsetWidth).at(-1);if(!a)return null;let b=a.getBoundingClientRect();return {x:b.x+b.width/2,y:b.y+b.height/2}})()");
  assert.ok(xy,'Missing context target '+name);
  for (const type of ['mousePressed','mouseReleased'])await command('Input.dispatchMouseEvent',{type,button:'right',clickCount:1,...xy});
  await snap(name);
  console.log(await run("[...document.querySelectorAll('[role=menuitem]')].filter(e=>e.offsetWidth).map(e=>e.innerText).join(' | ')"));
  if(name==='column_context'){
    const detail="document.querySelector('#capture-column-picker details')";
    const port=detail+".querySelector('input')";
    await run(detail+".querySelector('summary').click()");
    assert.equal(await run(detail+'.open'),true);
    assert.equal(await run(port+'.checked'),false);
    await snap('column_address',port+'.click()');
    assert.equal(await run(port+'.checked'),true);
    await run(port+'.click()');
    assert.equal(await run(port+'.checked'),false);
    await run(detail+".querySelector('summary').click()");
  }
  if(name==='rule_context'){
    const point=await run("(()=>{const a=[...document.querySelectorAll('[role=menuitem]')].find(e=>e.offsetWidth&&e.innerText.includes('移动到')); const b=a.getBoundingClientRect();return {x:b.x+30,y:b.y+12}})()");
    for(const type of ['mousePressed','mouseReleased'])await command('Input.dispatchMouseEvent',{type,button:'left',clickCount:1,...point});
    await snap('rule_move');
    assert.equal(await run("!!document.querySelector('#navigation-sidebar .rule-tree-prompt select')"),true);
  }
  for (const type of ['keyDown','keyUp'])await command('Input.dispatchKeyEvent' ,{type,key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
  if(name==='rule_context')assert.equal(await run("!!document.querySelector('#navigation-sidebar .rule-tree-prompt')"),false);
}
async function splitAndReturn(prefix) {
  const order=await run('tabs.groups[0].tabs.slice()');
  const move=async (side)=>{
    const tab=await run("(()=>{const r=document.querySelector('#workbench-tabs-"+side+" .active [data-action=workbench-tab]').getBoundingClientRect();return {x:r.left+12,y:r.top+12}})()");
    for(const type of ['mousePressed','mouseReleased'])await command('Input.dispatchMouseEvent',{type,button:'right',clickCount:1,...tab});
    await sleep(180);
    const item=await run("(()=>{const r=document.querySelector('[data-action=move-workbench-tab]:enabled').getBoundingClientRect();return {x:r.left+40,y:r.top+14}})()");
    for(const type of ['mousePressed','mouseReleased'])await command('Input.dispatchMouseEvent',{type,button:'left',clickCount:1,...item});
    await sleep(200);
  };
  await move(0);
  assert.deepEqual(await run('tabs.groups.map(g=>g.active)'),order.slice(-2));
  await snap(prefix+'_split');
  await move(1);
  assert.deepEqual(await run('tabs.groups.map(g=>g.tabs)'),[order]);
  assert.equal(await run('tabs.groups[0].active'),order.at(-1));
  await snap(prefix+'_rejoined');
  if(prefix!=='request')return;
  for(const [scene,side,x,y,cancel] of [
    ['tab_drag_cancel',0,1438,380,true],
    ['tab_drag_split',0,1438,380,false],
    ['tab_drag_return',1,610,54,false],
  ]){
    const from=await run("(()=>{const r=document.querySelector('#workbench-tabs-"+side+" .active [data-action=workbench-tab]').getBoundingClientRect();return {x:r.left+12,y:r.top+12}})()");
    const mouse=(type,point)=>command('Input.dispatchMouseEvent',{type,button:'left',buttons:type==='mouseReleased'?0:1,clickCount:1,...point});
    await mouse('mousePressed',from);
    await mouse('mouseMoved',{x:from.x+9,y:from.y});
    await mouse('mouseMoved',{x,y});
    assert.equal(await run("document.querySelector('#workspace-layout').hasAttribute('data-tab-dragging')"),true);
    if(cancel)for(const type of ['keyDown','keyUp'])await command('Input.dispatchKeyEvent',{type,key:'Escape',code:'Escape',windowsVirtualKeyCode:27});
    await mouse('mouseReleased',{x,y});
    await sleep(200);
    assert.deepEqual(await run('tabs.groups.map(g=>g.tabs)'),scene==='tab_drag_split'?[order.slice(0,-1),order.slice(-1)]:[order]);
    assert.equal(await run('tabs.groups[tabs.focused].active'),order.at(-1));
    await snap(scene);
    if(scene==='tab_drag_split'){
      for(const [x,text] of [[300,'http://left.test/a'],[946,'http://right.test/b']]){
        for(const type of ['mousePressed','mouseReleased'])await command('Input.dispatchMouseEvent',{type,x,y:134,button:'left',clickCount:1});
        await command('Input.insertText',{text});
        await sleep(250);
      }
      assert.deepEqual(await run('records.entries().slice(-2).map(({url,title})=>[url,title])'),[['http://left.test/a','left.test'],['http://right.test/b','right.test']]);
      await snap('split_urls');
    }
  }
}
async function headers(){
  const select=label=>run("[...document.querySelectorAll('.composer-http .view-tab')].find(e=>e.offsetWidth&&e.textContent.startsWith('"+label+"')).click()");
  await select("请求头");
  await sleep(180);
  const table="[...document.querySelectorAll('.composer-fields')].find(e=>e.offsetWidth)";
  const count=()=>run(table+".tBodies[0].rows.length");
  assert.equal(await count(),1);
  await snap('headers_blank');
  for(const [i,value] of ['first','v:2'].entries()){
    for (const [column,content] of ['X-Tag',value].entries()){
      await run(table+".tBodies[0].rows["+i+"].cells["+(1+column)+"].querySelector('input').focus()");
      await command('Input.insertText',{text:content});
      assert.equal(await count(),i+2);
    }
  }
  await run(table+".tBodies[0].rows[0].querySelector('input').click()");
  assert.equal(await run(table+".tBodies[0].rows[0].querySelector('input').checked"),false);
  await snap('headers_edited');
  await select("参数");
}

async function editors() {
  await run("navigate('collections')");
  await sleep(300);
  const newFolder={type:"create_folder",name:"示例集合"};
  const newRequest={type:"create_request",id:"示例集合",kind:"http"};
  for(const action of [newFolder,newRequest]){
    await run('send('+JSON.stringify({type:"collection",action,request:76000001})+')');
    await sleep(200);
  }
  await run("collections.refresh()");
  await sleep(250);
  await snap('collections_seeded');
  await context('collection_context','#navigation-sidebar .collection-folder-row');
  await context('request_context','#navigation-sidebar .collection-request-row');
  await run("send({type:'save_catalog_item',kind:'environments',request:76000002,entry:{name:'测试环境',variables:[]}})");
  await sleep(240);
  await run("collections.refresh();navigate('environments')");
  await sleep(330);
  await context('environment_context','#navigation-sidebar [data-environment]');
  for(const [name,part,kind] of [['rule','files',''],['resource','values','text'],['script','values','python']]){
    if(name!=='script')await run("navigate('"+(part==='values'?'values':'rules')+"')");
    await sleep(380);
    await snap(name+'_editor',"addRuleText([...ruleViews].find(v=>v.navigation&&v.part==='"+part+"'),{kind:'"+kind+"',group:'',name:'"+name+"'})");
    if(name==='resource')await splitAndReturn('rule');
    await context(name+'_context','#navigation-sidebar [data-rule-key][title="'+name+'"]');
  }
  await run("navigate('templates')");
  await sleep(300);
  await snap('template_editor',"document.querySelector('#navigation-sidebar [data-template]').click()");
  await command('Input.dispatchMouseEvent',{type:'mouseMoved',x:312,y:470});
  await snap('sidebar_hover');
  for(const [name,x] of [['sidebar_closed',312],['sidebar_reopened',52]]){
    for(const type of ['mousePressed','mouseReleased'])await command('Input.dispatchMouseEvent',{type,button:'left',x,y:470,clickCount:1});
    assert.equal(await run("document.getElementById('navigation-sidebar').hidden"),name==='sidebar_closed');
    await snap(name);
  }
  await command('Input.dispatchMouseEvent',{type:'mouseMoved',x:600,y:500});
}

async function dismiss(){
  await run("document.querySelectorAll('dialog[open]').forEach(d=>d.close())");
  await sleep(130);
}
async function extras(){
  await run("navigate('capture')");
  await sleep(170);

  for(const tool of ['ssl','access','upstream','upstream_tls','gateway','mirror','reverse','network_condition','report_server','library','proxy_terminal','highlights']){
    await snap(tool,"action('"+tool+"')");
    if(tool==='network_condition'){
      const pattern="document.querySelector('dialog[open] .workspace-editor input[type=text]')";
      assert.equal(await run(pattern+'.value'),'*');
      await run(pattern+'.select()');
      await command('Input.insertText',{text:'example.test:443'});
      await command('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
      await command('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
      await sleep(250);
      await snap('network_applied',"document.querySelector('dialog[open] .workspace-tool-section header button').click()");
      assert.equal(await run(pattern+'.value'),'example.test:443');
      assert.equal(await run("document.querySelector('dialog[open] .workspace-editor input[type=checkbox]').checked"),false);
    }
    await dismiss();
  }
  await run("navigate('tools')");
  await sleep(180);
  const tools=await run("Array.from(document.querySelectorAll('#navigation-sidebar [data-toolbox]'),b=>b.dataset.toolbox)");
  const cases=JSON.parse(await readFile(new URL('../toolbox.json',import.meta.url),'utf8'));
  for (const key of tools) {
    assert.match(key,/^[a-z0-9_]+$/);
    await snap("toolbox_"+key,"document.querySelector('#navigation-sidebar [data-toolbox="+key+"]')?.click()");
    if(cases[key]){
      const [text,expected]=cases[key];
      const panel="document.querySelector('dialog[open] .workspace-editor')";
      if(key==='color'){
        await run(panel+".querySelector('input[type=text]').select()");
        await command('Input.insertText',{text});
        await command('Input.dispatchKeyEvent',{type:'keyDown',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
        await command('Input.dispatchKeyEvent',{type:'keyUp',key:'Enter',code:'Enter',windowsVirtualKeyCode:13});
        await snap('toolbox_color_result');
        assert.deepEqual(await run("Array.from("+panel+".querySelectorAll('input[type=text]'),e=>e.value)"),expected);
      }else{
        if(key==='image')await run(panel+".querySelector('textarea').focus()");
        assert.equal(await run("document.activeElement === "+panel+".querySelector('textarea')"),true,key);
        await command('Input.insertText',{text});
        const buttons=panel+".querySelectorAll('.workspace-toolbar button')";
        await snap('toolbox_'+key+'_result',buttons+'['+(key==='image'?1:0)+'].click()');
        if(key==='image'){
          assert.deepEqual(await run("Array.from("+panel+".querySelectorAll('img'),e=>[e.naturalWidth,e.naturalHeight])[0]"),expected);
          assert.equal(await run(panel+".querySelector('select').disabled"),false);
        }else if(key==='qr'){
          assert.equal(await run(panel+".querySelector('canvas').width"),expected);
        }else{
          assert.equal(await run(panel+".querySelector('textarea[readonly]').value"),expected,key);
        }
        assert.equal(await run(buttons+'['+(key==='image'?2:1)+'].disabled'),false,key);
      }
      if(key==='image'||key==='color'){
        await run(panel+".querySelector('"+(key==='color'?'input[type=text]':'textarea')+"').select()");
        await command('Input.insertText',{text:'invalid!'});
        await snap('toolbox_'+key+'_error',key==='color'? "document.activeElement.blur()":panel+".querySelectorAll('.workspace-toolbar button')[1].click()");
        assert.ok(await run(panel+".querySelector('.workspace-error').textContent"));
      }
    }
    await dismiss();
  }
  await run("navigate('capture')");
  const server=createServer((req,res)=>{
    res.writeHead(200,{'Content-Type':'application/json'});
    res.end(JSON.stringify({ok:true,service:'recho'}));
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  try{
    const host='127.0.0.1:'+server.address().port;
    const port=await run('status.port');
    const path='http://'+host+'/api/status';
    await new Promise((resolve,reject)=>get({host:'127.0.0.1',port,path,headers:{Host:host},timeout:4500},res=>{
      res.resume();res.once('end',resolve);
    }).on('error',reject).on('timeout',()=>reject(Error("local request timed out"))));
    await sleep(400);
    await snap('capture_selected',"document.querySelector('#capture-grid .capture-row').click()");
    await snap('capture_detail',"setInspector(true)");
    assert.equal(await run("document.getElementById('detail-toggle').getAttribute('aria-expanded')"),'true');
    await context('capture_context','#capture-grid .capture-row');
    await snap('request_editor',"records.open({saved:{url:'"+path+"',kind:'http',method:'GET'}})");
  }finally{server.close();}
}
const composer="[...document.querySelectorAll('.composer-workspace')].find(el=>el.offsetWidth)";
async function protocolDialog(){
  const active=await run("tabs.groups[0].active");
  const source='syntax = "proto3";\nmessage Echo { string text = 1; }\nservice Demo { rpc Ping(Echo) returns (Echo); }';
  const panel="document.querySelector('#shell-dialog-content .workspace-editor')";
  const dialog=expr=>run('((p)=>{'+expr+'})('+panel+')');
  const waitReady=async()=>{
    for(let i=0;i<50;i++){
      await sleep(100);
      if(await dialog("return !p.querySelector('select').disabled"))return;
    }
    throw Error("Protobuf operation timed out");
  };
  for(const [stage,body] of [['protobuf_invalid','syntax = "proto3";\nmessage {'],['protobuf_saved',source]]){
    await dialog("p.querySelector('textarea').value="+JSON.stringify(body)+";p.querySelector('button').click()");
    await waitReady();
    assert.equal(await dialog("return p.querySelector('textarea').value"),body);
    const status=await dialog("return p.querySelector('[role=status]').textContent");
    assert.ok(status);
    assert.equal(status==='规范已保存',stage==='protobuf_saved',status);
    assert.equal(await dialog("return p.querySelector('select').options.length"),stage==='protobuf_saved'?2:1);
    await snap(stage);
  }
  const close=()=>run("document.querySelector('#shell-dialog footer [data-dialog-close]').click()");
  await close();
  assert.equal(await run('tabs.groups[0].active'),active);
  await run("action('protobuf')");
  await waitReady();
  await dialog("const s=p.querySelector('select');s.selectedIndex=1;s.dispatchEvent(new Event('change'))");
  await waitReady();
  assert.equal(await dialog("return p.querySelector('textarea').value"),source);
  await snap('protobuf_reopened');
  await close();
  assert.equal(await run('tabs.groups[0].active'),active);
  const button=label=>run("[..."+composer+".querySelectorAll('button')].find(b=>b.textContent==="+JSON.stringify(label)+").click()");
  await button('加载本地规范');
  const findMethod="[..."+composer+".querySelectorAll('select')].at(-1)";
  for(let i=0;i<50&&await run(findMethod+'.options.length')<2;i++)await sleep(100);
  assert.equal(await run(findMethod+'.options[1]?.value'),'/Demo/Ping');
  await run("((s)=>{s.selectedIndex=1;s.dispatchEvent(new Event('change'))})("+findMethod+")");
  await button('填入消息模板');
  const value=await run("[..."+composer+".querySelectorAll('textarea')].at(-1).value");
  assert.deepEqual(JSON.parse(value),{text:''});
  await snap('grpc_template');
}

async function benchmark(){
  await snap('first-https');
  await run("document.querySelector('dialog[open]')?.close()");
  await snap('live');
  await context('tab_context','[data-action=workbench-tab]');
  await context('column_context','#capture-grid .capture-heading:first-child');
  assert.equal(await run("!!document.querySelector('dialog[open]')"),false);
  for(const [id,nav] of Object.entries({collections:'collections',environments:'environments',history:'history',rules:'rules',resources:'values',templates:'templates',toolbox:'tools'})){
    await snap(id,"navigate('"+nav+"')");
  }
  await run("navigate('capture')");
  for (const [id,actionName] of Object.entries({settings:'page',connection:'connection',certificate:'certificate',mcp:'mcp',tokens:'tokens',about:'about',http:'new-request',rawHTTP:'new-raw',websocket:'new-websocket',grpc:'new-grpc',protobuf:'protobuf'})){
    await snap(id,actionName==='page'?"navigate('settings')":"action('"+actionName+"')");
    if(id==='http'){
      await command('Input.dispatchMouseEvent',{type:'mouseMoved',x:90,y:54});
      await snap('tab_hover');
      await command('Input.dispatchMouseEvent',{type:'mouseMoved',x:650,y:430});
      await headers();
    }
    if(id==='rawHTTP')await splitAndReturn('request');
    if(id==='websocket'){
      const proxy=composer+".querySelector('input[type=checkbox]')";
      const address=composer+".querySelector('input[placeholder=留空时使用当前代理]')";
      await run(proxy+".click()");
      assert.ok(await run(address+".offsetWidth"));
      await snap('websocket_proxy');
      await run(proxy+".click()");
      assert.equal(await run(address+".offsetWidth"),0);
    }
    if(id==='protobuf')await protocolDialog();
    await run("document.querySelectorAll('dialog[open]').forEach(d=>d.close())");
    await sleep(100);
  }
  await editors();
  await extras();
  await run("navigate('collections')");
  await sleep(350);
  for(const [scene,index] of [['workspace_import',2],['workspace_export',3],['collection_overview',0]]){
    await run("document.querySelector('.collection-sidebar-header button:last-child').click()");
    await sleep(180);
    const entries="[...document.querySelectorAll('[role=menuitem]')].filter(e=>e.offsetWidth)";
    assert.deepEqual(await run(entries+".map(b=>b.innerText.trim())"),["集合总览","从剪贴板导入","导入工作区…","导出工作区…"]);
    if(index===2)await snap('collection_more');
    await run(entries+"["+index+"].click()");
    await snap(scene);
    if(index){
      assert.equal(await run("document.querySelector('#shell-dialog').open"),true);
      await run("document.querySelector('#shell-dialog footer [data-dialog-close]').click()");
      assert.equal(await run("document.querySelector('#shell-dialog').open"),false);
    }else assert.ok(await run("document.body.innerText.includes('示例集合') && document.body.innerText.includes('下一页')"));
  }
}
try{
  await bind();
  await command('Emulation.setDeviceMetricsOverride',{width:1450,height:900,deviceScaleFactor:1,mobile:false});
  for(let i=0;i<100;i++) {if(await run("typeof action==='function' && typeof status==='object' && !!status"))break;await sleep(150);}
  assert.equal(await run("typeof action === 'function' && !!status && !status.system_proxy"),true);
  await benchmark();
}finally{
  ws?.close();
  if(app.exitCode===null){
    app.kill();
    await Promise.race([new Promise(resolve=>app.once('exit',resolve)),sleep(1000)]);
  }
  assert.equal(dirname(profile),base);
  await rm(profile,{recursive:true,force:true,maxRetries:10,retryDelay:200});
}
