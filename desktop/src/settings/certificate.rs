use super::*;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Certificate {
    page: String,
    pending: Option<&'static str>,
    error: String,
    notice: String,
    data: Value,
    code: Option<Arc<Image>>,
    show_qr: bool,
    pub(super) first: bool,
}

impl Certificate {
    pub(super) fn can_go_back(&self) -> bool {
        !matches!(self.page.as_str(), "local" | "manual")
    }
    pub(super) fn caption(&self) -> &'static str {
        if self.first && self.data["trusted"] != true {
            "稍后安装"
        } else {
            "完成"
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn title(&self) -> &'static str {
        match self.page.as_str() {
            "local" | "manual" if self.first => "首次 HTTPS 调试",
            "details" => "CA 证书信息",
            "exports" => "导出 CA 证书",
            "android" | "usb" => "安装 CA 证书到 Android",
            "ios" => "安装 CA 证书到 iOS",
            "firefox" => "安装 CA 证书到 Firefox",
            "java" => "安装 CA 证书到 Java VM",
            "magisk" => "安装 CA 证书到 Magisk",
            _ => "安装 CA 证书到本机",
        }
    }
    pub(super) fn open(&mut self, page: &str, client: &Client) {
        self.page = page.into();
        self.show_qr = true;
        match page {
            "android" | "ios" => self.request("network", None, client),
            "usb" => self.request("android_devices", None, client),
            "local" | "details" | "magisk" => self.request("check", None, client),
            _ => {}
        }
    }
    fn request(&mut self, action: &'static str, serial: Option<&str>, client: &Client) {
        if self.pending.is_some() {
            return;
        }
        self.pending = Some(action);
        self.error.clear();
        self.notice.clear();
        client.send(json!({"type":"certificate","action":action,"serial":serial}));
    }
    pub(super) fn receive(&mut self, msg: &Value, cx: &mut Context<Settings>) {
        let action = self.pending.take();
        self.error = string(&msg["error"]).into();
        self.notice = string(&msg["notice"]).into();
        if let Some(text) = msg["copy"].as_str() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
            self.notice = tr("已复制").into();
        }
        if let Some(obj) = msg.as_object() {
            if self.data.is_null() {
                self.data = json!({});
            }
            if self.data["jdk"] != msg["jdk"] {
                self.data["java_trusted"] = Value::Null;
            }
            if !self.error.is_empty() {
                match action {
                    Some("android_devices" | "android_pick") => self.data["devices"] = Value::Null,
                    Some("java_pick" | "java_check" | "java_trust") => {
                        self.data["java_trusted"] = Value::Null
                    }
                    Some("trust" | "untrust" | "check") => self.data["trusted"] = Value::Null,
                    Some("network") => self.data["lan"] = Value::Null,
                    _ => {}
                }
            }
            for (k, v) in obj {
                if !matches!(k.as_str(), "copy" | "error" | "notice" | "type") {
                    self.data[k] = v.clone();
                }
            }
        }
        if !msg["download"].is_null() {
            self.code = toolbox::qr_png(&msg["download"])
                .ok()
                .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
        }
    }
}

impl Settings {
    pub(crate) fn ca_trust(&self) -> &'static str {
        let info = &self.ca.data;
        if info["trusted"] == true {
            "系统已信任"
        } else if info["trusted"].is_null() {
            "信任状态未知"
        } else if info["installed"] == true {
            "已安装，尚未信任"
        } else {
            "尚未安装"
        }
    }
    fn ca_action(&self, title: &'static str, action: &'static str, cx: &Context<Self>) -> Button {
        btn(title)
            .disabled(
                self.ca.pending.is_some()
                    || self.isolated && matches!(action, "trust" | "untrust" | "java_trust"),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let description = match action {
                    "trust" => tr("仅在本机为你要调试的 HTTPS 连接信任此 CA。").to_string(),
                    "untrust" => tr("确认移除 Recho CA 的系统信任。").to_string(),
                    "java_trust" => format!(
                        "{}  {}",
                        tr("安装 CA 到 Java 信任库"),
                        string(&this.ca.data["jdk"])
                    ),
                    _ => {
                        this.ca.request(action, None, &this.client);
                        cx.notify();
                        return;
                    }
                };
                let view = cx.weak_entity();
                confirm(
                    title,
                    description,
                    "确认",
                    action == "untrust",
                    window,
                    cx,
                    move |_, cx| {
                        let _ = view.update(cx, |s, cx| {
                            s.ca.request(action, None, &s.client);
                            cx.notify();
                        });
                    },
                );
            }))
    }
    pub(super) fn certificate(&self, c: Colors, cx: &Context<Self>) -> Div {
        let state = &self.ca;
        let info = &state.data;
        let active = state.page.as_str();
        let link = |page: &'static str, title: &'static str| {
            Button::new(page)
                .small()
                .label(tr(title))
                .h(px(26.))
                .px(px(7.))
                .disabled(state.pending.is_some())
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.ca.open(page, &s.client);
                    cx.notify();
                    w.refresh();
                }))
        };
        let mut body = stack();
        if matches!(active, "android" | "usb" | "local" | "manual") {
            let tabs = if matches!(active, "local" | "manual") {
                [("local", "自动"), ("manual", "手动")]
            } else {
                [("android", "Wi-Fi 下载"), ("usb", "USB / ADB")]
            };
            body = body.child(
                row()
                    .h(px(30.))
                    .px(px(4.))
                    .gap(px(4.))
                    .bg(c.chrome)
                    .children(tabs.map(|(page, title)| {
                        link(page, title).ghost().when(page == active, |el| {
                            el.bg(c.surface).border_1().border_color(c.line)
                        })
                    })),
            );
            if state.first {
                body = body.child(div().py(px(10.)).child(tr(
                    "信任 Recho CA 后，调试时默认解密经过 Recho 的 HTTPS 流量。",
                )));
            }
        }
        if state.can_go_back() {
            body = body.child(row().child(link("ca-back", "返回").on_click(cx.listener(
                |s, _, w, cx| {
                    s.ca.open("local", &s.client);
                    cx.notify();
                    w.refresh();
                },
            ))));
        }
        let action = |title, id| self.ca_action(title, id, cx);
        let export = || action("导出 .crt", "export_der");
        let trusted = info["trusted"] == true;
        let trust = self.ca_trust();
        let item = |title: &'static str, text: &str| {
            row()
                .child(label(title).w(px(128.)))
                .child(div().flex_1().child(text.to_owned()))
                .child(copy(title, text.to_owned()))
        };
        let step = |title, description, actions: Div| {
            stack()
                .gap(px(4.))
                .border_1()
                .border_color(c.line)
                .rounded(px(6.))
                .px(px(12.))
                .py(px(8.))
                .child(label(title))
                .child(tr(description))
                .child(actions)
        };
        body=match active{
            "local"=>body.child(label(trust))
              .child(row().child(if trusted{action("移除信任","untrust")}else{action("安装并信任","trust")})
                  .child(action("重新检查","check")).child(link("details","查看 CA 证书")))
              .when(!state.first,|el|el.child(row().children([("android","Android"),("ios","iOS"),("firefox","Firefox"),("java","Java VM"),("magisk","Magisk")].map(|(page,title)|link(page,title))))),
            "manual"=>body.child(step("导出 CA 证书","保存 Recho 的公开根证书。",row().child(export())))
                .child(step(if cfg!(windows){"将证书导入当前用户"}else{"导入到登录钥匙串"},if cfg!(windows){
                "打开 .crt，选择「安装证书 → 当前用户」，将证书放入「受信任的根证书颁发机构」。"
            }else{"在钥匙串访问中打开「登录」，导入 .crt 后打开证书，展开「信任」，将 SSL 设为「始终信任」。"},
              row().child(action(if cfg!(windows){"打开证书管理器"}else{"打开钥匙串访问"},"open_keychain")).child(action("重新检查信任","check")))),
            "details"|"exports"=>{
                if active=="details" {
                    body=body.child(label(trust));
                    for (title,key) in [("主题","subject"),("签发者","issuer"),("序列号","serial"),("有效期起始","not_before"),("有效期截止","not_after"),("SHA-256","sha256"),("SHA-1","sha1"),("Android 文件名","android_name")] {
                        if let Some(value)=info[key].as_str(){body=body.child(item(title,value));}
                    }
                }
                body.child(row().child(action("复制 PEM","copy")).child(action("在文件管理器中显示","reveal")).child(export())
                    .child(action("导出 .pem","export_pem")).child(action("导出 .0","export_android")).child(action("导出 Magisk 模块 (.zip)","export_magisk")))
            }
            "android"|"ios"|"usb"=>{
                if active=="usb" {
                    body=body.child(hint("用 USB 连接手机，开启 USB 调试，并在手机上批准调试授权。",c))
                       .child(row().child(action("刷新设备","android_devices")).child(action("ADB 路径…","android_pick")).child(string(&info["adb"]).to_string()));
                    let devices=info["devices"].as_array().map_or(&[][..],Vec::as_slice);
                    if devices.is_empty(){body=body.child(hint("未发现连接的设备",c));}
                    for (index,dev) in devices.iter().enumerate(){
                        let serial=string(&dev["serial"]);
                        let status=match string(&dev["state"]){"device"=>tr("已连接"),"unauthorized"=>tr("请在设备上授权 USB 调试"),"offline"=>tr("离线"),s=>s};
                        let mut device=row().child(format!("{}   {}   {}",string(&dev["model"]),serial,status));
                        for (title,cmd) in [("发送 CA 证书","android_send"),("打开设备安全设置","android_settings")]{
                            let serial=serial.to_string();
                            device=device.child(Button::new((cmd,index)).small().label(tr(title))
                                .disabled(dev["state"]!="device" || state.pending.is_some()).on_click(cx.listener(move|s,_,_,cx|{
                                    s.ca.request(cmd,Some(&serial),&s.client);cx.notify();
                                })));
                        }
                        body=body.child(device);
                    }
                }else if let Some(lan)=info["lan"].as_str(){
                    body=body.child(label("配置 Wi-Fi 代理")).child(hint("将手机与电脑连到同一网络，在手机的 Wi-Fi 设置中选择「手动代理」。",c))
                       .child(item("主机",lan)).child(item("端口",&self.status["port"].to_string()))
                       .child(item("下载地址",string(&info["download"]["url"])))
                       .child(row().when(self.status["running"]!=true,|el|el.child(self.send("启动调试",json!({"type":"capture","running":true}),cx)))
                         .child(btn(if state.show_qr{"隐藏二维码"}else{"显示二维码"}).on_click(cx.listener(|s,_,_,cx|{s.ca.show_qr=!s.ca.show_qr;cx.notify();}))))
                       .when_some(state.code.clone().filter(|_|state.show_qr),|el,code|el.child(div().ml(px(1.)).flex_none().size(px(200.)).border_1().border_color(c.line).bg(white()).child(img(code).size(px(198.)))));
                }else{body=body.child(hint("将手机与电脑连接到同一局域网后，即可扫码下载 CA 证书。",c));}
                if active=="ios"{
                    body=body.child(hint("打开「设置 → 通用 → VPN 与设备管理」，选中下载的描述文件并安装。",c))
                     .child(hint("打开「设置 → 通用 → 关于本机 → 证书信任设置」，为 Recho CA 启用完全信任。",c));
                }else{body=body.child(hint("在 Android 设置中打开「安全 → 加密与凭据 → 安装证书 → CA 证书」，选择下载或发送到手机的证书。",c));}
                body.child(row().child(export()))
            }
            "java"=>body.child(label(match info["java_trusted"].as_bool(){Some(true)=>"CA 已安装到此 JDK",Some(false)=>"此 JDK 尚未安装 CA",None=>"未知证书安装状态"}))
             .child(hint("选择 JVM 实际使用的 JDK，Recho 会检查该 JDK 的 cacerts。",c))
             .child(row().child(action("选择 JDK 目录…","java_pick")).child(export()))
             .when_some(info["jdk"].as_str(),|el,jdk|el.child(item("Java 安装路径",jdk))
                .child(row().child(action("现在安装","java_trust").disabled(self.isolated || info["java_trusted"]!=false || state.pending.is_some()))
                    .child(action("重新检查","java_check")).child(action("复制手动安装命令","java_manual")))),
            "firefox"=>body.child(row().child(export())).child(item("设置地址","about:preferences#privacy"))
              .child(hint("打开「设置 → 隐私与安全 → 证书 → 查看证书 → 证书颁发机构 → 导入」，选择导出的 .crt。",c))
              .child(hint("勾选「信任此 CA 来标识网站」，然后保存。",c)),
            _=>body.child(hint("模块包含此 Recho 实例的公开 CA，适用于 Android 7–13 Magisk 设备。",c))
              .child(row().child(action("导出 Magisk 模块 (.zip)","export_magisk")))
              .when_some(info["android_name"].as_str(),|el,name|el.child(item("证书文件",name)))
              .child(hint("在设备上打开「模块 → 从本地安装」，选择导出的 ZIP，安装完成后重启设备。",c))
        };
        body.when(state.pending.is_some(), |el| el.child(hint("正在处理…", c)))
            .when(!state.error.is_empty(), |el| {
                el.child(
                    div()
                        .text_color(c.bad)
                        .child(tr_message(&state.error).to_owned()),
                )
            })
            .when(!state.notice.is_empty(), |el| {
                el.child(tr_message(&state.notice).to_owned())
            })
    }
}
