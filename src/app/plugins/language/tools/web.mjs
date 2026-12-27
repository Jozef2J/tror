import { TextDocument } from 'vscode-languageserver-textdocument'
import { getCSSLanguageService, getLESSLanguageService, getSCSSLanguageService } from 'vscode-css-languageservice'
import { getLanguageService as html } from 'vscode-html-languageservice'
import { getLanguageService as json } from 'vscode-json-languageservice'
import ts from 'typescript'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = process.cwd()
const packages = fileURLToPath(new URL('./node_modules/',import.meta.url))
const jquery = process.argv[2] === 'jquery'
const services = {html:html(),css:getCSSLanguageService(),less:getLESSLanguageService(),scss:getSCSSLanguageService(),json:json({}),jsonc:json({})}
let doc, service, tree, script
const send = message => {
    const body = Buffer.from(JSON.stringify({jsonrpc:'2.0',...message}))
    process.stdout.write('Content-Length: '+body.length+'\r\n\r\n')
    process.stdout.write(body)
}
const span = (d,start=0,size=0) => ({start:d.positionAt(start),end:d.positionAt(start+size)})
const inside = file => [root+path.sep,packages].some(dir=>path.resolve(file).startsWith(dir))
function javascript() {
    const current=fileURLToPath(doc.uri)
    const ambient=path.join(packages,'@types/jquery/index.d.ts')
    const compilerOptions={
        allowJs:true,checkJs:true,noEmit:true,skipLibCheck:true,target:ts.ScriptTarget.ESNext,
        module:ts.ModuleKind.NodeNext,moduleResolution:ts.ModuleResolutionKind.NodeNext,
        types:[],typeRoots:[path.join(packages,'@types')],allowSyntheticDefaultImports:true,
        paths: jquery?{jquery:[ambient]}:{}
    }
    const host={
        getCompilationSettings:()=>compilerOptions,
        getScriptFileNames:()=>[current,...(jquery?[ambient]:[])],
        getScriptVersion:()=>String(doc.version),
        getScriptSnapshot:file=>{
            const text=path.resolve(file)===current?doc.getText():host.readFile(file)
            if(text!==undefined)return ts.ScriptSnapshot.fromString(text)
        },
        getCurrentDirectory:()=>root,
        getDefaultLibFileName:o=>ts.getDefaultLibFilePath(o),
        fileExists:file=>inside(file)&&ts.sys.fileExists(file),
        readFile:file=>inside(file)?ts.sys.readFile(file):undefined
    }
    return ts.createLanguageService(host)
}
async function analyse(){
    const text=doc.getText()
    service=services[doc.languageId]
    if(!service){
        const file=fileURLToPath(doc.uri)
        script?.dispose()
        script=javascript()
        return [...script.getSyntacticDiagnostics(file),...script.getSemanticDiagnostics(file)].slice(0,200).map(d=>({
            message:ts.flattenDiagnosticMessageText(d.messageText,' '),range:span(doc,d.start,d.length),severity:1
        }))
    }
    if(doc.languageId==='html'){
        tree=service.parseHTMLDocument(doc)
        const out=[]
        const nodes=[...tree.roots]
        while(nodes.length&&out.length<200){
            const node=nodes.pop()
            if(!node.closed&&node.tag&&node.startTagEnd)out.push({message:'Unclosed tag <'+node.tag+'>',range:span(doc,node.start+1,node.tag.length),severity:2})
            for(const child of node.children)nodes.push(child)
        }
        return out
    }
    if(doc.languageId.startsWith('json')){
        tree=service.parseJSONDocument(doc)
        return service.doValidation(doc,tree,doc.languageId==='jsonc'?{comments:'ignore',trailingCommas:'ignore'}:{})
    }
    tree=service.parseStylesheet(doc)
    return service.doValidation(doc,tree)
}
async function respond(method,params){
    if(method==='initialize')return {capabilities:{textDocumentSync:1,completionProvider:{},definitionProvider:true,hoverProvider:true}}
    if(method==='textDocument/didOpen'||method==='textDocument/didChange'){
        const d=params.textDocument
        doc=TextDocument.create(d.uri,d.languageId||doc.languageId,d.version,d.text??params.contentChanges[0].text)
        const diagnostics=await analyse()
        send({method:'textDocument/publishDiagnostics',params:{uri:d.uri,version:d.version,diagnostics:diagnostics.slice(0,200)}})
        return
    }
    if(!doc||!params?.position)return null
    const pos=params.position, file=fileURLToPath(doc.uri), at=doc.offsetAt(pos)
    if(method==='textDocument/completion'){
        if(service){
            const choices=await service.doComplete(doc,pos,tree)
            return choices?.items?.slice(0,1200).map(i=>({label:i.label,insertText:i.insertText,insertTextFormat:i.insertTextFormat,textEdit:i.textEdit,detail:i.detail}))??[]
        }
        return script.getCompletionsAtPosition(file,at,{})?.entries.slice(0,3500).map(i=>({label:i.name,detail:i.kind}))??[]
    }
    if(method==='textDocument/hover'){
        if(service)return service.doHover?.(doc,pos,tree)??null
        const inf=script.getQuickInfoAtPosition(file,at)
        return inf?{contents:ts.displayPartsToString(inf.displayParts)}:null
    }
    if(method==='textDocument/definition'){
        if(service)return service.findDefinition?.(doc,pos,tree)??null
        return (script.getDefinitionAtPosition(file,at)||[]).filter(d=>path.resolve(d.fileName).startsWith(root+path.sep)).map(d=>{
            const uri=pathToFileURL(d.fileName).href
            const other=path.resolve(d.fileName)===file?doc:TextDocument.create(uri,doc.languageId,1,ts.sys.readFile(d.fileName)||'')
            return {uri,range:span(other,d.textSpan.start,d.textSpan.length)}
        })
    }
    return null
}
let buf=Buffer.alloc(0)
for await(const chunk of process.stdin){
    buf=Buffer.concat([buf,chunk])
    for(;;){
        const end=buf.indexOf('\r\n\r\n')
        if(end<0)break
        const length=Number(buf.subarray(0,end).toString().split(':')[1])
        if(buf.length<end+4+length)break
        const {id,method,params}=JSON.parse(buf.subarray(end+4,end+4+length))
        buf=buf.subarray(end+4+length)
        try{
            const result=await respond(method,params)
            if(id!==undefined)send({id,result:result??null})
        }catch{
            if(id!==undefined)send({id,error:{code:-32603,message:'Analysis failed'}})
            else if(method?.startsWith('textDocument/did'))process.exit(1)
        }
    }
}
