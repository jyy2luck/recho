const pythonScriptStarter = {
  request: `from recho import *

def onRequest(context, request):
    # 打印请求 URL
    # print(context.url)

    # 设置查询参数和请求头
    # request.queries["preview"] = "1"
    # request.headers["X-Debug"] = "1"

    # 替换正文，或从本地文件读取正文
    # request.body = "Hello, Recho"
    # request.body.textFromFile("~/Desktop/body.json")

    # 解析并修改 JSON 正文
    # request.body.jsonify()
    # request.body["preview"] = True

    return request
`,
  response: `from recho import *

def onResponse(context, response):
    # 打印状态码和原请求 URL
    # print(response.code, response.request.url)

    # 设置响应状态码和响应头
    # response.code = 201
    # response.headers["X-Debug"] = "1"

    # 解析并修改 JSON 正文
    # response.body.jsonify()
    # response.body["preview"] = True

    return response
`,
};
