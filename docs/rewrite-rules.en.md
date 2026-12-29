# Rewrite rules quick reference

Open **Rules** to write match conditions and actions. Use **Rule resources** (Values) to store reusable bodies, configurations and scripts. Each rule file can contain multiple lines. Start a comment with `#`. Turn on the switch next to a file to enable its rules.

Start each line with a domain or URL followed by one or more actions. A domain may include a path. Use `*` for all domains, `includeFilter://m:POST` for POST requests only, or `excludeFilter://m:POST` to skip POST requests.

```text
api.test/items reqBody://{request.json} includeFilter://m:POST
api.test/items resBody://{response.json}
```

`{request.json}` refers to a resource with that name in the root folder. Use `{A.a}` for the resource named `a` in folder A, `{B.a}` for its counterpart in B, and `{A.test.a}` for a nested folder. You can write simple content inline as `(hello)`.

If a resource named `A.a` exists at the root, `{A.a}` resolves to that resource first. To specify `a` in folder A explicitly, use `{/A/a}`.

Use the editor toolbar to insert and combine snippets. Open **Filters** or **Respond directly** to pick a condition or status code. Press Tab to move between placeholders and Esc to finish. Type an action prefix or enter `{` after an action to open suggestions. A folder prefix such as `{A.` narrows the list. Use the arrow keys to select a suggestion and press Enter or Tab to accept it.

You can combine request and response scripts on a single line. See [Script rules](script-rules.en.md).

## Five common actions

| Action | Example | Result |
| --- | --- | --- |
| Replace request | `api.test/items reqBody://{request.json}` | Replace the request body before sending it upstream. |
| Replace response | `api.test/items resBody://{response.json}` | Replace the upstream response body. |
| Redirect URL | `api.test/items http://127.0.0.1:18771/items` | Forward directly to the target URL and return its response on the same client request. |
| Modify request | `api.test/items reqHeaders://x-debug=1 urlParams://mode=test` | Set a request header and a query parameter. |
| Modify response | `api.test/items resHeaders://x-debug=1 replaceStatus://201` | Set a response header and change the status code. |

To route a domain or path to an IP address while preserving the URL and Host header, use `127.0.0.1:18771 api.test/items` or `api.test/items host://127.0.0.1:18771`. Omit the target port to keep the request port. When specifying a target URL, add `/*` at the end to append the original path and query, as in `api.test http://127.0.0.1:18771/test/*`.

One IP address can serve multiple domains, as in `127.0.0.1 a.example.test b.example.test`. With a target domain such as `api.test staging.test`, the proxy uses the new domain and keeps the original scheme, path and query.

Use `file://{response.json}` or `statusCode://404` to respond directly from the proxy. Use `replaceStatus://404` to change the status code of an upstream response. Use `method://PATCH` to change the method sent upstream.

When `api.test/items D:\mock_data\response.json` or `api.test/items file://D:\mock_data\response.json` matches, the proxy serves the local file. Wrap absolute paths containing spaces in double quotes. A missing file returns 404.

`api.test/items includeFilter://m:POST resBody://{response.json} statusCode://400` returns a 400 response with the specified body for POST requests only. Use `reqDelay://1000` to delay forwarding the request or `resDelay://2000` to delay the response. Delays are in milliseconds.

## Edit bodies, headers and query parameters

- `reqReplace://old=new` and `resReplace://old=new` replace text in UTF-8 bodies. A resource can contain a JSON object such as `{"old":"new","/[0-9]+/g":"number"}`. Supported regex flags are `g`, `i`, `m` and `s`.
- `reqMerge://{request-patch.json}` and `resMerge://{response-patch.json}` merge JSON object fields. For `application/x-www-form-urlencoded` bodies they update parameters by name. You can also specify `key=value` directly.
- `reqHeaders` and `resHeaders` accept `key=value`, a JSON object, or one `Header: Value` per line. A JSON value of `null` removes the corresponding header.
- `headerReplace://req.accept:html=plain` replaces part of a request header value. `headerReplace://res.content-type:html=plain` does the same for a response header. Use `delete://reqHeaders.x-debug|urlParams.tmp` to remove a request header and a query parameter, or `delete://resHeaders.x-debug` to remove a response header.
- `urlParams://mode=test` overwrites `mode` and preserves other parameters. To append another parameter with the same name, use `reqEdits://{query-append.json}` with the resource content `[ {"type":"queryAdd","replacement":"mode=extra"} ]`.
- `reqEdits` and `resEdits` accept an ordered list of Recho edits. Types include `body`, `headerAdd`, `headerReplace` and `headerRemove`. Request edits also support `queryAdd`, `queryReplace` and `queryRemove`. Available fields include `search`, `replacement`, `regex`, `caseSensitive` and `enabled`.

Earlier settings take precedence when changes to the same header or query parameter conflict. Use `lineProps://important` to raise the priority of a rule.

## Local example

Import the [five example rules](../engine/fixtures/rewrite-rules.json) from **Rules** and enable all five files. The examples use `127.0.0.1:18771` as the upstream server and `rewrite.test` as the target domain. Change the port to use your local echo server.

Use `example.test breakpoint://request` for a request breakpoint and `example.test breakpoint://response` for a response breakpoint. Put scripts and breakpoints for the same stage on separate lines. Scripts still run when breakpoints are disabled.

## Request filters

Prefix a domain with `$` to require an exact path, including any trailing slash. Omitting the query string ignores query parameters. Providing a query string requires a full match.

| Condition | Examples | Match |
| --- | --- | --- |
| Method | `m:POST`, `method=/^P.*/` | Method name or regular expression |
| Request header | `reqH:user-agent=Android` | Header contains Android, ignoring case |
| Header presence | `req.token`, `reqH:!token` | Present or absent |
| Request body | `b:gameId`, `body:!/debug/i` | Contains gameId or fails the debug regex |
| URL | `*/api/*`, `!/debug/i` | Wildcard path or negated regex on the full URL |

Use `includeFilter://` or `excludeFilter://`. Any matching inclusion suffices. A matching exclusion always takes precedence. Request header aliases include req, reqH, reqHeader, reqHeaders, h and header. Plain strings match substrings. For exact matches, use an anchored regex and escape special characters. Rust regex syntax excludes lookaround and backreferences. Body filters read the body before forwarding, subject to the request size limit.

This rule runs a display script only for POST requests with Android in the User-Agent. A missing User-Agent excludes the request.

```text
example.test/api includeFilter://m:POST excludeFilter://reqH:user-agent!=Android afterResScript://{inspect}
```
