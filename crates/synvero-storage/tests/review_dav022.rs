use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Duration;
use synvero_core::{FilterConfig,PathFilter};
use synvero_storage::{Endpoint,WebDavEndpoint};

fn listing(base: &str, body:&'static str) -> Result<Vec<String>,String> {
    let server=TcpListener::bind("127.0.0.1:0").unwrap();
    let uri=format!("http://{}{base}",server.local_addr().unwrap());
    let worker=std::thread::spawn(move || {
        let (mut client,_)=server.accept().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader=BufReader::new(&client);
        let mut length=0;
        loop {
            let mut line=String::new();
            assert!(reader.read_line(&mut line).unwrap()>0);
            if line.trim().is_empty(){break;}
            if let Some(len)=line.to_lowercase().strip_prefix("content-length:") {
                length=len.trim().parse::<usize>().unwrap();
            }
        }
        reader.read_exact(&mut vec![0u8;length]).unwrap();
        write!(client,"HTTP/1.1 207 Multi-Status\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
    });
    let ep=WebDavEndpoint::from_uri(&uri);
    let filter=PathFilter::from_config(&FilterConfig::default()).unwrap();
    let result=ep.scan(&filter,false).map(|items|items.into_keys().collect()).map_err(|e|e.to_string());
    worker.join().unwrap();
    result
}


#[test]
fn w11_duplicate_sizes(){
    let result=listing("/dav",r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/dav/x</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>1</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/dav/x</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>2</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert!(result.is_err(),"Ambiguous scan accepted: {result:?}");
}
#[test]
fn w12_wrong_depth(){
    let result=listing("/dav",r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/dav/folder/x</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>1</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert!(result.is_err(),"Ambiguous scan accepted: {result:?}");
}
#[test]
fn w13_valid_child(){
    let result=listing("/dav",r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/dav/x</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>1</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert_eq!(result.unwrap(),vec!["x"]);
}
#[test]
fn w14_valid_unicode(){
    let result=listing("/dav",r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/dav/K%C3%A4se.txt</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>1</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert_eq!(result.unwrap(),vec!["Käse.txt"]);
}
fn dav_request(case:u8) {
    let server=TcpListener::bind("127.0.0.1:0").unwrap();
    let uri=format!("http://{}/dav",server.local_addr().unwrap());
    server.set_nonblocking(true).unwrap();
    let worker=std::thread::spawn(move || {
        let start=std::time::Instant::now();
        let mut methods=Vec::new();
        while start.elapsed()<Duration::from_secs(5) {
            let Ok((mut client,_))=server.accept() else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader=BufReader::new(&client);
            let mut request=String::new();
            reader.read_line(&mut request).unwrap();
            let method=request.split_whitespace().next().unwrap().to_string();
            let mut length=0;
            let mut chunks=false;
            let mut overwrite=String::new();
            loop {
                let mut line=String::new();
                assert!(reader.read_line(&mut line).unwrap()>0);
                if line.trim().is_empty(){break;}
                let lower=line.to_lowercase();
                if let Some(len)=lower.strip_prefix("content-length:") {length=len.trim().parse::<usize>().unwrap();}
                if lower.contains("transfer-encoding: chunked"){chunks=true;}
                if let Some(v)=lower.strip_prefix("overwrite:"){overwrite=v.trim().to_owned();}
            }
            if chunks {
                loop {
                    let mut line=String::new();
                    reader.read_line(&mut line).unwrap();
                    let n=usize::from_str_radix(line.trim(),16).unwrap();
                    reader.read_exact(&mut vec![0u8;n+2]).unwrap();
                    if n==0 {break;}
                }
            } else {reader.read_exact(&mut vec![0u8;length]).unwrap();}
            let status=match (case,method.as_str()){
                (23,"GET")=>"503 Service Unavailable",
                (22,"MOVE")=>"412 Precondition Failed",
                (_,"GET")=>"404 Not Found",
                _=>"201 Created"
            };
            write!(client,"HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            let done=case==23 || method=="DELETE" || (case==21 && method=="MOVE");
            methods.push((method,overwrite));
            if done {break;}
        }
        methods
    });
    let ep=WebDavEndpoint::from_uri(&uri);
    match case {
        21=>{
            let r=ep.rename_file_exclusive("old","new");
            let calls=worker.join().unwrap();
            assert!(r.is_err() || calls.iter().any(|(m,h)|m=="MOVE" && h=="f"),"{calls:?}");
        }
        22=>{
            let r=ep.write_new_exclusive("a.txt",&mut std::io::Cursor::new(b"abc"),0,Some(3));
            let calls=worker.join().unwrap();
            assert!(matches!(r,Err(synvero_storage::StorageError::Io{source,..}) if source.kind()==std::io::ErrorKind::AlreadyExists));
            assert!(calls.iter().any(|(m,h)|m=="MOVE" && h=="f"));
            assert!(calls.iter().any(|(m,_)|m=="DELETE"));
        }
        _=>{
            let r=ep.stat_file("file");
            let calls=worker.join().unwrap();
            assert!(r.is_err(),"503 became {r:?}, {calls:?}");
        }
    }
}
#[test]
fn w21_dav_exclusive_rename(){dav_request(21)}
#[test]
fn w22_dav_exclusive_create_412(){dav_request(22)}
#[test]
fn w23_dav_stat_distinguishes_unavailable(){dav_request(23)}
