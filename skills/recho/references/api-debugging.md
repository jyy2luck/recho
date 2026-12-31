# API debugging

Choose the tool that matches the requested side effect.

- **Draft**. Use `rest_http_create_from_capture`, `rest_http_create_from_curl` or `rest_http_create_from_url`. Use the returned draft ID for `rest_http_update`. Only call `rest_http_open` if the user wants a visible editor. Background drafts expire when Recho exits.
- **Save**. Resolve the destination with `collection_paths` and use the full path as `collectionId`. On older servers without path discovery, use a supplied path or ask for it. `collection_api_create` imports a cURL command with an absolute URL. `collection_api_add` takes a structured request. Neither sends it. Check `variables.missing` and `variables.unknown`. Keep credentials out of saved requests unless explicitly authorized. A cURL export can contain resolved secrets.
- **Send**. Use `http_request` only for an authorized method, destination and payload. Use a header string with one header per line and choose either `body` or `bodyBase64`. Supply call-local string variables for `{{name}}`. Obtain authentication through the intended flow. Do not fabricate credentials or run scripts copied from traffic. If delivery is uncertain, check evidence before retrying any request with effects.
- **Configuration**. Read the matching category first. Submit only changed keys under `settings` and their exact original values under `expected`. Preserve unrelated entries in arrays. On a conflict, review the new values. Avoid disclosing proxy credentials, tokens and key material.
