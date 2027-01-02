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
fn v11_encoded_base_with_space_is_valid() {
    let result=listing("/team%20files",r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/team%20files/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/team%20files/x.txt</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>8</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert_eq!(result.unwrap(),vec!["x.txt"]);
}

#[test]
fn v12_self_must_be_a_collection() {
    let result=listing("/dav",r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>5</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert!(result.is_err(),"A file was accepted as an empty collection: {result:?}");
}

#[test]
fn v13_exclusive_upload_never_requests_overwrite() {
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
            let status=if method=="GET"||method=="HEAD" {"404 Not Found"} else {"201 Created"};
            write!(client,"HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            let done=method=="MOVE";
            methods.push((method,overwrite));
            if done {break;}
        }
        methods
    });
    let ep=WebDavEndpoint::from_uri(&uri);
    let response=ep.write_new_exclusive("a.txt",&mut std::io::Cursor::new(b"abc"),0,Some(3));
    let calls=worker.join().unwrap();
    assert!(response.is_err() || calls.iter().any(|(m,h)|m=="MOVE" && h=="f"),
        "Exclusive creation published without Overwrite: F: {calls:?}");
}

#[test]
fn v14_valid_empty_collection() {
    let result=listing("/dav",r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert!(result.unwrap().is_empty());
}
