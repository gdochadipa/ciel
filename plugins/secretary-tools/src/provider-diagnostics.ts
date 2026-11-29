// Derive owner hints from a finite code vocabulary, never upstream error prose.
type Diagnostic={provider:'google';http_status:number|null;category:string;guidance:string};
/** Preserve safe Google response evidence at the model-facing bridge boundary. */
export function providerDiagnostic(code:string):Diagnostic|undefined {
 const statuses:Record<string,number>={google_http_400:400,google_http_401:401,google_http_403:403,google_http_404:404,google_http_409:409,google_http_412:412,google_http_422:422,google_http_429:429,google_http_500:500,google_http_502:502,google_http_503:503,google_http_504:504};
 const status=Object.hasOwn(statuses,code)?statuses[code]:undefined;
 const evidence=(category:string,guidance:string):Diagnostic=>({provider:'google',http_status:status??null,category,guidance});
 switch(code){
  case 'google_http_400':case 'google_http_422':return evidence('invalid_request','Check the selected file, tab and area.');
  case 'google_http_401':return evidence('authentication','Ask the operator to check credentials privately.');
  case 'google_http_403':return evidence('access_denied','Check sharing, principal, OAuth scope, enabled API and organization policy. HTTP 403 alone does not identify the cause.');
  case 'google_http_404':return evidence('not_found_or_hidden','Check the link and sharing; Google may hide an inaccessible resource.');
  case 'google_http_409':case 'google_http_412':return evidence('conflict','Inspect the operation and reread source before a fresh preview.');
  case 'google_http_429':return evidence('rate_limited','Wait before another bounded read; quota upgrades require an owner decision.');
  case 'google_http_500':case 'google_http_502':case 'google_http_503':case 'google_http_504':return evidence('provider_temporary','A bounded read retry may help. Observe an ambiguous write without resending.');
  case 'google_timeout':return evidence('timeout','No timely response was observed. Inspect write state before any further edit.');
  case 'google_transport':return evidence('connection','Check connectivity; no HTTP status was observed.');
  default:return undefined;
 }
}
