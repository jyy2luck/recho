// node gpui/tests/compare.mjs — after recording both desktop workbenches.
import {readFile,writeFile} from 'node:fs/promises';
import {resolve,join} from 'node:path';
import assert from 'node:assert/strict';

const root=resolve('app/build/parity');
const groups=[
  ['左侧导航','侧栏与内容区分别切换。检查选中状态、目录宽度、搜索、滚动和空状态。', {
    live:'工作台',collections:'集合',environments:'环境变量',history:'全部历史',rules:'规则',resources:'规则资源',templates:'模板管理',toolbox:'工具箱'
  }],
  ['侧栏交互','两边在模板页派发鼠标事件，分别断言收起与恢复状态。',{
    sidebar_hover:'箭头悬浮',sidebar_closed:'收起侧栏',sidebar_reopened:'恢复侧栏'
  }],
  ['工作台标签','对两个独立请求和两份规则文档分别触发右键移动。两端都检查左右选中项、合并后的顺序和当前标签。请求另测实际跨栏拖放及取消。',{
    tab_hover:'未选中标签悬浮',request_split:'请求移到右侧',request_rejoined:'请求移回左侧',rule_split:'规则资源移到右侧',rule_rejoined:'规则资源移回左侧',
    tab_drag_cancel:'拖至边缘后取消',tab_drag_split:'拖至右边缘分屏',split_urls:'左右栏分别编辑请求地址',tab_drag_return:'拖回左栏空白处合并'
  }],
  ['右键菜单','核对触发对象、项目顺序、禁用态及子菜单。规则菜单额外检查打开移动目录与 Esc 取消，未执行删除。',{
    capture_context:'抓包行',column_context:'抓包表头',column_address:'地址分区与服务器端口',tab_context:'工作台标签',collection_context:'集合',request_context:'集合中的请求',environment_context:'环境',rule_context:'规则',rule_move:'规则移动目录与取消',resource_context:'规则资源',script_context:'脚本'
  }],
  ['请求与数据','请求编辑器的布局、请求和响应标签、脚本和操作入口。抓包使用本地 HTTP 服务，随机端口和请求时间不同。',{
    capture_selected:'选中抓包行',capture_detail:'抓包详情',collections_seeded:'集合目录',collection_more:'更多集合操作',collection_overview:'集合总览',workspace_import:'工作区导入与取消',workspace_export:'工作区导出与取消',http:'HTTP',headers_blank:'空请求头表',headers_edited:'重复请求头与禁用行',rawHTTP:'HTTP 报文',websocket:'WebSocket',websocket_proxy:'WebSocket 代理地址显隐',grpc:'gRPC',protobuf:'Protobuf',protobuf_invalid:'规范校验失败',protobuf_saved:'规范保存',protobuf_reopened:'重开规范并读回',grpc_template:'本地规范与消息模板',request_editor:'从抓包打开请求',library:'书签与对比池'
  }],
  ['规则与脚本','使用隔离测试草稿与内置 Python 模板。检查正文编辑、工具栏、行号、调试区域和未保存状态。',{
    rule_editor:'规则正文',resource_editor:'规则资源正文',script_editor:'脚本编辑',template_editor:'脚本模板',highlights:'自动高亮'
  }],
  ['调试与代理','检查配置分组、开关、校验提示及保存入口。没有在本机变更系统代理、证书信任或执行更新。',{
    'first-https':'首次 HTTPS 调试',connection:'连接',certificate:'证书',ssl:'SSL 代理',upstream_tls:'上游 TLS',access:'访问控制',upstream:'上游代理',gateway:'网关',mirror:'镜像',reverse:'反向代理',network_condition:'网络调节',network_applied:'回车应用网络条件',report_server:'报告服务器',proxy_terminal:'代理终端'
  }],
  ['应用设置','核对首屏、弹窗和状态。自动更新未接入 GPUI 发布渠道。',{
    settings:'设置',mcp:'MCP',tokens:'访问令牌',about:'关于'
  }],
  ['工具箱','逐项核对输入框、下拉选项、工具按钮与弹窗布局。',{
    toolbox_base64:'Base64',toolbox_base64_result:'Base64 初始焦点与编码',toolbox_url:'URL',toolbox_url_result:'URL 编码结果',toolbox_jwt:'JWT',toolbox_jwt_result:'JWT 解析结果',toolbox_json_escape:'JSON 转义',toolbox_json_escape_result:'JSON 转义结果',toolbox_unicode:'Unicode',toolbox_unicode_result:'Unicode 转义结果',toolbox_hash:'Hash',toolbox_hmac:'HMAC',toolbox_aes:'AES',toolbox_json:'JSON',toolbox_json_result:'JSON 格式化结果',toolbox_xml:'XML',toolbox_xml_result:'XML 格式化结果',toolbox_hex:'Hex',toolbox_hex_result:'Hex 字节视图',toolbox_image:'图片',toolbox_image_error:'图片输入错误',toolbox_image_result:'图片预览',toolbox_color:'色彩',toolbox_color_error:'色彩输入错误',toolbox_color_result:'色彩格式同步',toolbox_timestamp:'时间戳',toolbox_uuid:'UUID',toolbox_regex:'正则表达式',toolbox_qr:'二维码',toolbox_qr_result:'二维码生成',toolbox_ip:'IP 查询'
  }],
];
const rows=groups.flatMap(([section,notes,items])=>Object.entries(items).map(([key,label])=>({section,notes,key,label})));
assert.equal(new Set(rows.map(r=>r.key)).size,106);
const review=JSON.parse(await readFile(new URL('./review.json',import.meta.url),'utf8'));
assert.deepEqual(Object.keys(review).sort(),rows.map(r=>r.key).sort());
for (const row of rows) {
  const [changed,open,status='仍有差异']=review[row.key];
  assert.ok(changed&&open&&['仍有差异','交互已验证','待复测'].includes(status),row.key);
  Object.assign(row,{changed,open,status});
}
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
.review{display:grid;grid-template-columns:1fr 1fr;gap:16px;line-height:1.65;margin:10px 0 0}.review div{border-left:3px solid #aaa;padding-left:10px}.review div+div{border-color:#b87a25}#status{padding:3px 9px;font-size:13px;font-weight:500;border-radius:5px;background:#fff1d6;color:#784b0a}#status[data-ok=true]{background:#e2f4ea;color:#195d38}summary{cursor:pointer}table{border-collapse:collapse;width:100%}td,th{text-align:left;padding:7px;border-bottom:1px solid #ddd}td:first-child{white-space:nowrap}td:nth-child(2){min-width:98px}header,main{padding:12px 20px}header{display:flex;gap:12px;align-items:center;border-bottom:1px solid #d5d5d5;flex-wrap:wrap}
h1{font-size:16px;margin:0 auto 0 0}button,select{padding:4px 10px;border-radius:6px;border:1px solid #ccc;background:white;color:inherit;height:30px}
button{cursor:pointer}button:hover{background:#eee}button:focus-visible,select:focus-visible{outline:2px solid #111}
section{display:grid;grid-template-columns:1fr 1fr;gap:16px}figure{margin:0;min-width:0}figcaption{font-size:14px;font-weight:600;padding:12px 0}img{width:100%;border:1px solid #d5d5d5}p{color:#575757;line-height:1.8}h2{font-size:16px;margin:0}
section.single{grid-template-columns:1fr}section.single figure{max-width:1450px;margin:auto}
@media(max-width:900px){section{grid-template-columns:1fr}}
</style><header><h1>Recho　桌面工作台对照</h1><select id="filter" aria-label="按验收状态筛选"><option value="">全部场景（${rows.length}）</option>${[...new Set(rows.map(r=>r.status))].map(status=>`<option value="${status}">${status}（${rows.filter(r=>r.status===status).length}）</option>`).join('')}</select><button id="prev">← 上一项</button><select id="page" aria-label="选择要查看的页面"></select><button id="next">下一项 →</button><span id="count"></span><button id="layout">上下排列</button></header>
<main><h2><span id="heading"></span>　<span id="status"></span></h2>
<div class="review"><div><b>本轮改动与核对</b><br><span id="changed"></span></div><div><b>剩余差异与验证范围</b><br><span id="open"></span></div></div><section><figure><figcaption>原版 · WebView2</figcaption><a target="_blank"><img alt="原版截图"></a></figure><figure><figcaption>GPUI Kit + Fast</figcaption><a target="_blank"><img alt="GPUI 截图"></a></figure></section>
<p>Windows x64　·　1450 × 900　·　点击截图查看原图　·　使用左右方向键切换页面</p>
<p id="note"></p><details id="all"><summary>逐项验收记录与剩余问题</summary><table><thead><tr><th>场景</th><th>状态</th><th>本轮改动与核对</th><th>剩余差异与验证范围</th></tr></thead><tbody id="body"></tbody></table></details>
<p>采集于 Windows x64。图像尺寸已核验。40 组弹窗左侧导航栏同一位置的遮罩像素一致，标题栏、间距及控件仍需逐项检查。交互已验证只涵盖本项注明的操作。已核对请求和规则资源的右键分屏与合并。已实测拖至右边缘、Esc 取消及拖回空白处。溢出列表、键盘焦点和深色模式仍需复测。未更改系统代理或证书信任。截图使用独立临时目录，随机端口、时间、UUID 和后台标签可能不同。</p></main>
<script>
const data=${JSON.stringify(rows)};
let rows=data;const get=id=>document.getElementById(id);
const page=get('page');
function rebuild(){
  rows=data.filter(r=>!get('filter').value||r.status===get('filter').value);
  page.replaceChildren();get('body').replaceChildren();
  let group;
  for(const r of rows){
  if(group?.label!==r.section){group=document.createElement('optgroup');group.label=r.section;page.append(group)}
  group.append(new Option(r.label,r.key));
  const entry=get('body').insertRow();
  const link=document.createElement('button');link.textContent=r.label;entry.insertCell().append(link);
  link.onclick=()=>{show(rows.indexOf(r));window.scrollTo(0,0)};
  for(const value of [r.status,r.changed,r.open])entry.insertCell().textContent=value;
  }
}
function show(i){
  i=(i+rows.length)%rows.length;page.selectedIndex=i;
  const r=rows[i];get('count').textContent=(i+1)+' / '+rows.length;
  get('heading').textContent=r.section+'  ·  '+r.label;get('note').textContent=r.notes;
  for(const name of ['changed','open','status']) get(name).textContent=r[name];
  get('status').dataset.ok=r.status==='交互已验证';
  document.querySelectorAll('figure a').forEach((a,n)=>{a.href=(n?'native/':'legacy/')+r.key+'.png';a.firstElementChild.src=a.href});
  location.hash=r.key;
}
rebuild();
get('filter').onchange=()=>{rebuild();show(0)};
page.onchange=()=>show(page.selectedIndex);
get('next').onclick=()=>show(page.selectedIndex+1);get('prev').onclick=()=>show(page.selectedIndex-1);
get('layout').onclick=()=>get('layout').textContent=document.querySelector('section').classList.toggle('single')?'左右排列':'上下排列';
document.onkeydown=e=>{if(e.target.tagName==='SELECT')return;if(e.key==='ArrowRight')get('next').click();if(e.key==='ArrowLeft')get('prev').click()};
show(Math.max(0,rows.findIndex(r=>r.key===location.hash.slice(1))));
</script></html>`;
await writeFile(join(root,'index.html'),html);
console.log('Verified '+rows.length+' pairs of screenshots in '+root);
