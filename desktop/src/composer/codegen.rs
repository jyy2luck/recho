use super::{payload, text};
use serde_json::{Map, Value, json};

pub(crate) const FORMATS: &[(&str, &str, &str)] = &[
    ("dart-dio", "Dart · Dio", "dart"),
    ("go-native", "Go · Native", "go"),
    ("java-async-http", "Java · AsyncHttp", "java"),
    ("java-http-client", "Java · HttpClient", "java"),
    ("java-okhttp", "Java · OkHttp", "java"),
    ("java-unirest", "Java · Unirest", "java"),
    ("javascript-axios", "JavaScript · Axios", "js"),
    ("javascript-fetch", "JavaScript · Fetch", "js"),
    ("javascript-jquery", "JavaScript · jQuery", "js"),
    ("javascript-xhr", "JavaScript · XHR", "js"),
    ("kotlin-okhttp", "Kotlin · OkHttp", "kt"),
    ("node-axios", "Node.js · Axios", "mjs"),
    ("node-fetch", "Node.js · Fetch", "mjs"),
    ("node-native", "Node.js · Native", "mjs"),
    ("node-request", "Node.js · Request", "mjs"),
    ("node-unirest", "Node.js · Unirest", "mjs"),
    ("php-curl", "PHP · cURL", "php"),
    ("php-guzzle", "PHP · Guzzle", "php"),
    ("python-http-client", "Python · http.client", "py"),
    ("python-httpx", "Python · HTTPX", "py"),
    ("python-requests", "Python · Requests", "py"),
    ("shell-curl", "Shell · cURL", "sh"),
];

pub(crate) fn generate(
    draft: &Value,
    variables: &Map<String, Value>,
    format: &str,
) -> Result<String, String> {
    if format == "python-httpx" {
        return payload::request_code(draft, variables);
    }
    if format == "shell-curl" {
        return payload::curl_for_code(draft, variables);
    }
    let effective = payload::payload(draft, variables)?;
    let request = Request {
        method: text(&effective, "method"),
        url: text(&effective, "url"),
        headers: text(&effective, "headers")
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim(), value.trim_start()))
            .collect(),
        body: text(&effective, "body"),
        binary: effective["bodyBase64"].as_str(),
    };
    if request.has_body()
        && matches!(request.method, "GET" | "HEAD")
        && matches!(
            format,
            "javascript-fetch"
                | "node-fetch"
                | "javascript-xhr"
                | "javascript-jquery"
                | "java-okhttp"
                | "kotlin-okhttp"
        )
    {
        return Err("该客户端不支持为 GET 或 HEAD 附加请求体".into());
    }
    let verify = draft["verifyTLS"] != false;
    let redirects = payload::redirect_limit(draft)?;
    let output = match format {
        "dart-dio" => dart(&request, redirects),
        "go-native" => go(&request, verify, redirects),
        "java-async-http" | "java-http-client" | "java-okhttp" | "java-unirest" => {
            java(&request, format, redirects)
        }
        "javascript-axios" | "javascript-fetch" | "javascript-jquery" | "javascript-xhr"
        | "node-axios" | "node-fetch" | "node-native" | "node-request" | "node-unirest" => {
            javascript(&request, format, redirects)
        }
        "kotlin-okhttp" => kotlin(&request, redirects),
        "php-curl" | "php-guzzle" => php(&request, format, verify, redirects),
        "python-http-client" | "python-requests" => {
            let digest = if draft["authorizationType"] == "Digest" && format == "python-requests" {
                Some((
                    payload::render(text(draft, "authorizationUser"), variables)?,
                    payload::render(text(draft, "authorizationSecret"), variables)?,
                ))
            } else {
                None
            };
            python(&request, format, verify, redirects, digest)
        }
        _ => return Err("不支持该代码格式".into()),
    };
    Ok(output)
}

struct Request<'a> {
    method: &'a str,
    url: &'a str,
    headers: Vec<(&'a str, &'a str)>,
    body: &'a str,
    binary: Option<&'a str>,
}

impl Request<'_> {
    fn has_body(&self) -> bool {
        !self.body.is_empty() || self.binary.is_some_and(|body| !body.is_empty())
    }

    fn pairs(&self, line: impl Fn(&str, &str) -> String) -> String {
        self.headers
            .iter()
            .map(|&(name, value)| line(name, value))
            .collect()
    }
}

fn quote(value: &str) -> String {
    json!(value).to_string()
}

fn interpolation_literal(value: &str) -> String {
    quote(value).replace('$', "\\$")
}

fn dart(request: &Request, redirects: u64) -> String {
    let method = interpolation_literal(request.method);
    let url = interpolation_literal(request.url);
    let headers = request.pairs(|name, value| {
        format!(
            "    [{}, {}],\n",
            interpolation_literal(&name.to_ascii_lowercase()),
            interpolation_literal(value)
        )
    });
    let data = if let Some(body) = request.binary {
        format!("\n    data: base64Decode({}),", quote(body))
    } else if request.has_body() {
        format!(
            "\n    data: utf8.encode({}),",
            interpolation_literal(request.body)
        )
    } else {
        String::new()
    };
    let convert = if data.is_empty() {
        ""
    } else {
        "import 'dart:convert';\n"
    };
    let follow = redirects > 0;
    format!(
        r#"{convert}import 'package:dio/dio.dart';

Future<void> main() async {{
  final headers = <String, List<String>>{{}};
  for (final entry in <List<String>>[
{headers}  ]) {{
    (headers[entry[0]] ??= []).add(entry[1]);
  }}
  final dio = Dio();
  final response = await dio.request<List<int>>(
    {url},{data}
    options: Options(method: {method}, headers: headers, followRedirects: {follow},
      maxRedirects: {redirects}, responseType: ResponseType.bytes, validateStatus: (_) => true),
  );
  print(response.statusCode);
  print(response.data);
  dio.close();
}}
"#
    )
}

fn go(request: &Request, verify: bool, redirects: u64) -> String {
    let method = quote(request.method);
    let url = quote(request.url);
    let headers = request.pairs(|name, value| {
        if name.eq_ignore_ascii_case("host") {
            return format!("\treq.Host = {}\n", quote(value));
        }
        if name.eq_ignore_ascii_case("content-length") {
            return String::new();
        }
        format!("\treq.Header.Add({}, {})\n", quote(name), quote(value))
    });
    let (base64, body) = request.binary.map_or_else(|| ("", format!("\tbody := []byte({})\n", quote(request.body))),
        |body| ("\t\"encoding/base64\"\n", format!("\tbody, err := base64.StdEncoding.DecodeString({})\n\tif err != nil {{ log.Fatal(err) }}\n", quote(body))));
    let (tls, transport) = if verify {
        ("", "")
    } else {
        (
            "\t\"crypto/tls\"\n",
            "\ttransport := http.DefaultTransport.(*http.Transport).Clone()\n\ttransport.TLSClientConfig = &tls.Config{InsecureSkipVerify: true}\n\tclient.Transport = transport\n",
        )
    };
    format!(
        r#"package main

import (
	"bytes"
{base64}{tls}	"io"
	"log"
	"net/http"
	"os"
)

func main() {{
{body}	req, err := http.NewRequest({method}, {url}, bytes.NewReader(body))
	if err != nil {{ log.Fatal(err) }}
{headers}	client := &http.Client{{CheckRedirect: func(_ *http.Request, via []*http.Request) error {{
		if len(via) > {redirects} {{ return http.ErrUseLastResponse }}
		return nil
	}}}}
{transport}	response, err := client.Do(req)
	if err != nil {{ log.Fatal(err) }}
	defer response.Body.Close()
	log.Print(response.Status)
	if _, err := io.Copy(os.Stdout, response.Body); err != nil {{ log.Fatal(err) }}
}}
"#
    )
}

fn java(request: &Request, format: &str, redirects: u64) -> String {
    let method = quote(request.method);
    let url = quote(request.url);
    let body = request.binary.map_or_else(
        || {
            format!(
                "{}.getBytes(java.nio.charset.StandardCharsets.UTF_8)",
                quote(request.body)
            )
        },
        |body| format!("java.util.Base64.getDecoder().decode({})", quote(body)),
    );
    let has_body = request.has_body();
    let follow = redirects > 0;
    let headers = |call: &str| {
        request.pairs(|name, value| {
            format!("    request.{call}({}, {});\n", quote(name), quote(value))
        })
    };
    let main = match format {
        "java-async-http" => {
            let headers = headers("addHeader");
            let body = if has_body {
                "    request.setBody(body);\n"
            } else {
                ""
            };
            format!(
                r#"    var request = new org.asynchttpclient.RequestBuilder(method).setUrl(url).setFollowRedirect({follow});
{headers}{body}    try (var client = org.asynchttpclient.Dsl.asyncHttpClient()) {{
      var response = client.executeRequest(request.build()).get();
      System.out.println(response.getStatusCode());
      System.out.println(response.getResponseBody());
    }}"#
            )
        }
        "java-http-client" => {
            let headers = headers("header");
            let publisher = if has_body {
                "ofByteArray(body)"
            } else {
                "noBody()"
            };
            let follow = if follow { "NORMAL" } else { "NEVER" };
            format!(
                r#"    System.setProperty("jdk.httpclient.allowRestrictedHeaders", "connection,content-length,expect,host,upgrade");
    var client = java.net.http.HttpClient.newBuilder().followRedirects(java.net.http.HttpClient.Redirect.{follow}).build();
    var request = java.net.http.HttpRequest.newBuilder(java.net.URI.create(url));
{headers}    request.method(method, java.net.http.HttpRequest.BodyPublishers.{publisher});
    var response = client.send(request.build(), java.net.http.HttpResponse.BodyHandlers.ofString());
    System.out.println(response.statusCode());
    System.out.println(response.body());"#
            )
        }
        "java-okhttp" => {
            let headers = headers("addHeader");
            let required = matches!(
                request.method,
                "POST" | "PUT" | "PATCH" | "PROPPATCH" | "REPORT"
            );
            let body = if has_body || required {
                "okhttp3.RequestBody.create(body, null)"
            } else {
                "null"
            };
            format!(
                r#"    var client = new okhttp3.OkHttpClient.Builder().followRedirects({follow}).build();
    var request = new okhttp3.Request.Builder().url(url).method(method, {body});
{headers}    try (var response = client.newCall(request.build()).execute()) {{
      System.out.println(response.code());
      System.out.println(response.body().string());
    }}"#
            )
        }
        _ => {
            let headers = headers("header");
            let execute = if has_body {
                "request.body(body).asString()"
            } else {
                "request.asString()"
            };
            format!(
                r#"    try (var client = kong.unirest.core.Unirest.spawnInstance()) {{
      client.config().followRedirects({follow});
      var request = client.request(method, url);
{headers}      var response = {execute};
      System.out.println(response.getStatus());
      System.out.println(response.getBody());
    }}"#
            )
        }
    };
    format!(
        r#"public class Main {{
  public static void main(String[] args) throws Exception {{
    String method = {method};
    String url = {url};
    byte[] body = {body};
{main}
  }}
}}
"#
    )
}

fn kotlin(request: &Request, redirects: u64) -> String {
    let method = interpolation_literal(request.method);
    let url = interpolation_literal(request.url);
    let headers = request.pairs(|name, value| {
        format!(
            "    request.addHeader({}, {})\n",
            interpolation_literal(name),
            interpolation_literal(value)
        )
    });
    let required = matches!(
        request.method,
        "POST" | "PUT" | "PATCH" | "PROPPATCH" | "REPORT"
    );
    let body = if let Some(body) = request.binary {
        format!(
            "java.util.Base64.getDecoder().decode({}).toRequestBody()",
            quote(body)
        )
    } else if request.has_body() || required {
        format!(
            "{}.encodeToByteArray().toRequestBody()",
            interpolation_literal(request.body)
        )
    } else {
        "null".into()
    };
    let follow = redirects > 0;
    format!(
        r#"import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

fun main() {{
    val client = OkHttpClient.Builder().followRedirects({follow}).build()
    val request = Request.Builder().url({url}).method({method}, {body})
{headers}    client.newCall(request.build()).execute().use {{ response ->
        println(response.code)
        println(response.body?.string())
    }}
}}
"#
    )
}

fn javascript(request: &Request, format: &str, redirects: u64) -> String {
    let method = quote(request.method);
    let url = quote(request.url);
    let headers = request.pairs(|name, value| format!("  [{}, {}],\n", quote(name), quote(value)));
    let body = if let Some(body) = request.binary {
        if format.starts_with("node-") {
            format!("Buffer.from({}, 'base64')", quote(body))
        } else {
            format!(
                "Uint8Array.from(atob({}), c => c.charCodeAt(0))",
                quote(body)
            )
        }
    } else if request.has_body() {
        quote(request.body)
    } else {
        "undefined".into()
    };
    let source = format!(
        "const method = {method};\nconst url = {url};\nconst headerPairs = [\n{headers}];\nconst body = {body};\n"
    );
    let header_map = "const headers = Object.create(null);\nfor (const [name, value] of headerPairs) (headers[name.toLowerCase()] ??= []).push(value);\n";
    let follow = redirects > 0;
    match format {
        "javascript-fetch" | "node-fetch" => {
            let redirect = if follow { "follow" } else { "manual" };
            format!(
                r#"{source}
(async () => {{
  const response = await fetch(url, {{ method, headers: headerPairs, body, redirect: '{redirect}' }});
  console.log(response.status, await response.text());
}})().catch(console.error);
"#
            )
        }
        "javascript-axios" | "node-axios" => {
            let import = if format == "node-axios" {
                "import axios from 'axios';\n\n"
            } else {
                "// Load Axios before running this script.\n"
            };
            format!(
                r#"{import}{source}{header_map}
axios({{ method, url, headers, data: body, maxRedirects: {redirects}, validateStatus: () => true }})
  .then(response => console.log(response.status, response.data))
  .catch(console.error);
"#
            )
        }
        "javascript-jquery" => format!(
            r#"// Load jQuery before running this script.
{source}
jQuery.ajax({{
  method, url, data: body, processData: false, contentType: false,
  beforeSend(xhr) {{
    for (const [name, value] of headerPairs) xhr.setRequestHeader(name, value);
  }},
  complete(xhr) {{ console.log(xhr.status, xhr.responseText); }},
}});
"#
        ),
        "javascript-xhr" => format!(
            r#"{source}
const xhr = new XMLHttpRequest();
xhr.open(method, url);
for (const [name, value] of headerPairs) xhr.setRequestHeader(name, value);
xhr.onload = () => console.log(xhr.status, xhr.responseText);
xhr.onerror = () => console.error('Request failed');
xhr.send(body);
"#
        ),
        "node-native" => format!(
            r#"import http from 'node:http';
import https from 'node:https';

{source}
const target = new URL(url);
const transport = target.protocol === 'https:' ? https : http;
const names = new Set(headerPairs.map(([name]) => name.toLowerCase()));
if (!names.has('host')) headerPairs.push(['Host', target.host]);
if (body !== undefined && !names.has('content-length') && !names.has('transfer-encoding')) {{
  headerPairs.push(['Content-Length', String(Buffer.byteLength(body))]);
}}
const request = transport.request(target, {{ method, headers: headerPairs.flat() }}, response => {{
  console.log(response.statusCode);
  response.pipe(process.stdout);
}});
request.on('error', console.error);
request.end(body);
"#
        ),
        "node-request" => format!(
            r#"import request from 'request';

{source}{header_map}
request({{ method, url, headers, body, followAllRedirects: {follow}, maxRedirects: {redirects} }}, (error, response, data) => {{
  if (error) console.error(error);
  else console.log(response.statusCode, data);
}});
"#
        ),
        _ => format!(
            r#"import unirest from 'unirest';

{source}{header_map}
const request = unirest(method, url).headers(headers).redirect({follow});
if (body !== undefined) request.send(body);
request.end(response => {{
  if (response.error) console.error(response.error);
  else console.log(response.status, response.body);
}});
"#
        ),
    }
}

fn php(request: &Request, format: &str, verify: bool, redirects: u64) -> String {
    let literal = |value: &str| format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"));
    let method = literal(request.method);
    let url = literal(request.url);
    let body = request.binary.map_or_else(
        || literal(request.body),
        |body| format!("base64_decode({}, true)", literal(body)),
    );
    let follow = redirects > 0;
    if format == "php-curl" {
        let headers =
            request.pairs(|name, value| format!("    {},\n", literal(&format!("{name}: {value}"))));
        let content = if request.has_body() {
            "    CURLOPT_POSTFIELDS => $body,\n"
        } else {
            ""
        };
        let host = if verify { 2 } else { 0 };
        format!(
            r#"<?php
$method = {method};
$url = {url};
$body = {body};
$headers = [
{headers}];

$request = curl_init($url);
curl_setopt_array($request, [
    CURLOPT_CUSTOMREQUEST => $method,
    CURLOPT_HTTPHEADER => $headers,
{content}    CURLOPT_RETURNTRANSFER => true,
    CURLOPT_FOLLOWLOCATION => {follow},
    CURLOPT_MAXREDIRS => {redirects},
    CURLOPT_SSL_VERIFYPEER => {verify},
    CURLOPT_SSL_VERIFYHOST => {host},
]);
$response = curl_exec($request);
if ($response === false) throw new RuntimeException(curl_error($request));
echo curl_getinfo($request, CURLINFO_RESPONSE_CODE), PHP_EOL, $response, PHP_EOL;
"#
        )
    } else {
        let headers = request.pairs(|name, value| {
            format!(
                "    [{}, {}],\n",
                literal(&name.to_ascii_lowercase()),
                literal(value)
            )
        });
        let redirect = if follow {
            format!("['max' => {redirects}]")
        } else {
            "false".into()
        };
        format!(
            r#"<?php
require 'vendor/autoload.php';

$method = {method};
$url = {url};
$body = {body};
$headers = [];
foreach ([
{headers}] as [$name, $value]) {{
    $headers[$name][] = $value;
}}
$client = new GuzzleHttp\Client();
$response = $client->request($method, $url, [
    'headers' => $headers, 'body' => $body, 'verify' => {verify},
    'allow_redirects' => {redirect}, 'http_errors' => false,
]);
echo $response->getStatusCode(), PHP_EOL, $response->getBody(), PHP_EOL;
"#
        )
    }
}

fn python(
    request: &Request,
    format: &str,
    verify: bool,
    redirects: u64,
    digest: Option<(String, String)>,
) -> String {
    let method = quote(request.method);
    let url = quote(request.url);
    let headers =
        request.pairs(|name, value| format!("    ({}, {}),\n", quote(name), quote(value)));
    let (base64, body) = request.binary.map_or_else(
        || ("", format!("{}.encode('utf-8')", quote(request.body))),
        |body| {
            (
                "import base64\n",
                format!("base64.b64decode({})", quote(body)),
            )
        },
    );
    let source = format!(
        "{base64}\nmethod = {method}\nurl = {url}\nheaders = [\n{headers}]\nbody = {body}\n"
    );
    if format == "python-http-client" {
        let (tls, context) = if verify {
            ("", "")
        } else {
            ("import ssl\n", ", context=ssl._create_unverified_context()")
        };
        format!(
            r#"import http.client
{tls}from urllib.parse import urlsplit
{source}
parts = urlsplit(url)
path = parts.path or '/'
if parts.query:
    path += '?' + parts.query
if parts.scheme == 'https':
    conn = http.client.HTTPSConnection(parts.hostname, parts.port{context})
else:
    conn = http.client.HTTPConnection(parts.hostname, parts.port)
names = {{name.lower() for name, _ in headers}}
conn.putrequest(method, path, skip_host='host' in names, skip_accept_encoding='accept-encoding' in names)
for name, value in headers:
    conn.putheader(name, value.encode('utf-8'))
if body and 'content-length' not in names and 'transfer-encoding' not in names:
    conn.putheader('Content-Length', len(body))
conn.endheaders(body)
response = conn.getresponse()
print(response.status, response.read())
conn.close()
"#
        )
    } else {
        let digest = digest.map_or_else(String::new, |(user, secret)| {
            format!(
                "\n    session.auth = requests.auth.HTTPDigestAuth({}, {})",
                quote(&user),
                quote(&secret)
            )
        });
        let verify = if verify { "True" } else { "False" };
        let follow = if redirects > 0 { "True" } else { "False" };
        format!(
            r#"import requests
from urllib3._collections import HTTPHeaderDict
{source}
with requests.Session() as session:{digest}
    session.max_redirects = {redirects}
    request = session.prepare_request(requests.Request(method, url, data=body))
    names = {{name.lower() for name, _ in headers}}
    request.headers = HTTPHeaderDict((name, value) for name, value in request.headers.items() if name.lower() not in names)
    for name, value in headers:
        request.headers.add(name, value.encode('utf-8').decode('latin-1'))
    response = session.send(request, verify={verify}, allow_redirects={follow})
    print(response.status_code, response.text)
"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_client_gets_the_same_effective_request() {
        let mut draft = super::super::draft("http");
        draft["method"] = json!("PATCH");
        draft["url"] = json!("https://example.test/items?a=%2f&a=two");
        draft["headers"] = json!("X-Fixture: first\r\nX-Fixture: second");
        draft["body"] = json!("value={{fixture}}");
        let variables = Map::from_iter([("fixture".to_owned(), json!("ok'\\\n"))]);
        for &(format, _, _) in FORMATS {
            let code = generate(&draft, &variables, format)
                .unwrap_or_else(|error| panic!("{format}: {error}"));
            for expected in ["PATCH", "items?a=%2f&a=two", "first", "second", "value=ok"] {
                assert!(code.contains(expected), "{format}: {expected}");
            }
        }
        assert!(generate(&draft, &variables, "unknown").is_err());
    }

    #[test]
    fn preserves_binary_payloads_and_reports_client_body_limits() {
        let mut draft = super::super::draft("http");
        draft["method"] = json!("POST");
        draft["url"] = json!("http://127.0.0.1/");
        draft["bodyMode"] = json!("Base64");
        draft["body"] = json!("AP8K");
        for &(format, _, _) in FORMATS {
            let code = generate(&draft, &Map::new(), format).unwrap();
            assert!(code.contains("AP8K"), "{format}");
        }
        assert!(
            generate(&draft, &Map::new(), "shell-curl")
                .unwrap()
                .contains("--data-binary @-")
        );
        draft["method"] = json!("GET");
        assert!(generate(&draft, &Map::new(), "javascript-fetch").is_err());
    }
}
