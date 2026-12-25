// node gpui/tests/compare.mjs — after recording both desktop workbenches.
import {readFile,writeFile} from 'node:fs/promises';
import {resolve,join} from 'node:path';
import assert from 'node:assert/strict';

const root=resolve('app/build/parity');
const groups=[
  ['左侧导航','侧栏与内容区分别切换。检查选中状态、目录宽度、搜索、滚动和空状态。', {
    live:'工作台',collections:'集合',environments:'环境变量',history:'全部历史',rules:'规则',resources:'规则资源',templates:'模板管理',toolbox:'工具箱'
  }],
  ['右键菜单','核对触发对象、项目顺序、禁用态及子菜单。此处只记录菜单打开状态，未逐一执行删除等操作。',{
    capture_context:'抓包行',column_context:'抓包表头',tab_context:'工作台标签',collection_context:'集合',request_context:'集合中的请求',environment_context:'环境',rule_context:'规则',resource_context:'规则资源',script_context:'脚本'
  }],
  ['请求与数据','请求编辑器的布局、请求和响应标签、脚本和操作入口。抓包使用本地 HTTP 服务，随机端口和请求时间不同。',{
    capture_detail:'抓包详情',collections_seeded:'集合目录',http:'HTTP',rawHTTP:'HTTP 报文',websocket:'WebSocket',grpc:'gRPC',protobuf:'Protobuf',request_editor:'从抓包打开请求',library:'书签与对比池'
  }],
  ['规则与脚本','两侧均使用测试草稿，内容不同。检查正文编辑、工具栏、行号、调试区域和未保存状态。',{
    rule_editor:'规则正文',resource_editor:'规则资源正文',script_editor:'脚本编辑',template_editor:'脚本模板',highlights:'自动高亮'
  }],
  ['调试与代理','检查配置分组、开关、校验提示及保存入口。没有在本机变更系统代理、证书信任或执行更新。',{
    'first-https':'首次 HTTPS 调试',connection:'连接',certificate:'证书',ssl:'SSL 代理',upstream_tls:'上游 TLS',access:'访问控制',upstream:'上游代理',gateway:'网关',mirror:'镜像',reverse:'反向代理',network_condition:'网络调节',report_server:'报告服务器',proxy_terminal:'代理终端'
  }],
  ['应用设置','核对首屏、弹窗和状态。自动更新未接入 GPUI 发布渠道。',{
    settings:'设置',mcp:'MCP',tokens:'访问令牌',about:'关于'
  }],
  ['工具箱','逐项核对输入框、下拉选项、工具按钮与弹窗布局。',{
    toolbox_base64:'Base64',toolbox_url:'URL',toolbox_jwt:'JWT',toolbox_json_escape:'JSON 转义',toolbox_unicode:'Unicode',toolbox_hash:'Hash',toolbox_hmac:'HMAC',toolbox_aes:'AES',toolbox_json:'JSON',toolbox_xml:'XML',toolbox_hex:'Hex',toolbox_image:'图片',toolbox_color:'色彩',toolbox_timestamp:'时间戳',toolbox_uuid:'UUID',toolbox_regex:'正则表达式',toolbox_qr:'二维码',toolbox_ip:'IP 查询'
  }],
];
const rows=groups.flatMap(([section,notes,items])=>Object.entries(items).map(([key,label])=>({section,notes,key,label})));
assert.equal(new Set(rows.map(r=>r.key)).size,66);
for(const {key} of rows){
  for(const dir of ['legacy','native']){
    const file=join(root,dir,key+'.png');
    const png=await readFile(file);
    assert.equal(png.readUInt32BE(0),0x89504e47,file);
    assert.deepEqual([png.readUInt32BE(16),png.readUInt32BE(20)],[1450,900],file);
  }
}
const html=`<!doctype html><html lang="zh-CN"><meta charset="UTF-8">
<title>Recho · 桌面工作台对照</title>
<style>
*{box-sizing:border-box}body{margin:0;background:#fcfcfc;color:#262626;font:13px "Segoe UI","Microsoft YaHei UI",sans-serif}
header,main{padding:16px 24px}header{display:flex;gap:12px;align-items:center;border-bottom:1px solid #d5d5d5;flex-wrap:wrap}
h1{font-size:16px;margin:0 auto 0 0}button,select{padding:4px 10px;border-radius:6px;border:1px solid #ccc;background:white;color:inherit;height:30px}
button{cursor:pointer}button:hover{background:#eee}button:focus-visible,select:focus-visible{outline:2px solid #111}
section{display:grid;grid-template-columns:1fr 1fr;gap:16px}figure{margin:0;min-width:0}figcaption{font-size:14px;font-weight:600;padding:12px 0}img{width:100%;border:1px solid #d5d5d5}p{color:#575757;line-height:1.8}h2{font-size:16px;margin:0}
section.single{grid-template-columns:1fr}section.single figure{max-width:1450px;margin:auto}
@media(max-width:900px){section{grid-template-columns:1fr}}
</style><header><h1>Recho　桌面工作台对照</h1><button id="prev">← 上一项</button><select id="page" aria-label="选择要查看的页面"></select><button id="next">下一项 →</button><span id="count"></span><button id="layout">上下排列</button></header>
<main><h2 id="heading"></h2><p id="note"></p><section><figure><figcaption>原版 · WebView2</figcaption><a target="_blank"><img alt="原版截图"></a></figure><figure><figcaption>GPUI Kit + Fast</figcaption><a target="_blank"><img alt="GPUI 截图"></a></figure></section>
<p>Windows x64　·　1450 × 900　·　点击截图查看原图　·　使用左右方向键切换页面</p>
<p>原版包含应用内标题栏。GPUI 只截取客户区。截图用于核对可见状态，功能验证及未完成项见 specs/005-gpui-fast/comparison.md。</p></main>
<script>
const rows=${JSON.stringify(rows)};
const get=id=>document.getElementById(id);
const page=get('page');
let group;
for(const r of rows){
  if(group?.label!==r.section){group=document.createElement('optgroup');group.label=r.section;page.append(group)}
  group.append(new Option(r.label,r.key));
}
function show(i){
  i=(i+rows.length)%rows.length;page.selectedIndex=i;
  const r=rows[i];get('count').textContent=(i+1)+' / '+rows.length;
  get('heading').textContent=r.section+'  ·  '+r.label;get('note').textContent=r.notes;
  document.querySelectorAll('a').forEach((a,n)=>{a.href=(n?'native/':'legacy/')+r.key+'.png';a.firstElementChild.src=a.href});
  location.hash=r.key;
}
page.onchange=()=>show(page.selectedIndex);
get('next').onclick=()=>show(page.selectedIndex+1);get('prev').onclick=()=>show(page.selectedIndex-1);
get('layout').onclick=()=>get('layout').textContent=document.querySelector('section').classList.toggle('single')?'左右排列':'上下排列';
document.onkeydown=e=>{if(e.target===page)return;if(e.key==='ArrowRight')get('next').click();if(e.key==='ArrowLeft')get('prev').click()};
show(Math.max(0,rows.findIndex(r=>r.key===location.hash.slice(1))));
</script></html>`;
await writeFile(join(root,'index.html'),html);
console.log('Verified '+rows.length+' pairs of screenshots in '+root);
