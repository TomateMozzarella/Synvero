use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Duration;
use synvero_core::{FilterConfig,PathFilter};
use synvero_storage::{Endpoint,WebDavEndpoint};

fn listing(body:&'static str) -> Result<Vec<String>,String> {
    let server=TcpListener::bind("127.0.0.1:0").unwrap();
    let uri=format!("http://{}/dav",server.local_addr().unwrap());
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
fn n17_valid_webdav_listing() {
    let result=listing(r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/dav/a.txt</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>5</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert_eq!(result.unwrap(),vec!["a.txt"]);
}

#[test]
fn n18_webdav_missing_directory_entry_is_not_proof_of_empty_tree() {
    let result=listing(r#"<d:multistatus xmlns:d="DAV:"/>"#);
    assert!(result.is_err(),"No directory entry, scan still succeeded: {result:?}");
}

#[test]
fn n19_webdav_wrong_base_is_not_a_local_relative_path() {
    let result=listing(r#"<d:multistatus xmlns:d="DAV:">
    <d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    <d:response><d:href>/other/file.txt</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>8</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#);
    assert!(result.is_err(),"Unrelated response was accepted: {result:?}");
}
