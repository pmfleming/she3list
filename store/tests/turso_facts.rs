use std::{path::Path, sync::Arc, time::{Duration, Instant}};
use turso::core::{self, Connection, Database, DatabaseOpts, OpenFlags, OpenOptions, SqliteDialect, UnixIO, Value};

fn open(path: &Path, flags: OpenFlags) -> core::Result<Arc<Database>> {
    Database::open(Arc::new(UnixIO::new()?), path.to_str().unwrap(),
        OpenOptions::new(Arc::new(SqliteDialect)).flags(flags).db_opts(DatabaseOpts::new().with_multiprocess_wal(std::env::var("MP").is_ok())))
}
fn rows(c: &Arc<Connection>, sql: &str) -> core::Result<Vec<Vec<Value>>> { c.prepare(sql)?.run_collect_rows() }
fn ls(d: &Path) { for e in std::fs::read_dir(d).unwrap() { let e=e.unwrap(); println!("  {:?} {}", e.file_name(), e.metadata().unwrap().len()); } }

#[test]
fn probe() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.db");
    let db = open(&p, OpenFlags::default()).unwrap();
    let c = db.connect().unwrap();
    println!("journal {:?}", rows(&c, "PRAGMA journal_mode"));
    c.execute("PRAGMA synchronous=FULL").unwrap();
    c.execute("PRAGMA foreign_keys=ON").unwrap();
    c.execute("CREATE TABLE a__t(id INTEGER PRIMARY KEY, v TEXT NOT NULL, ts INTEGER) STRICT").unwrap();
    c.execute("CREATE INDEX a__i ON a__t(ts)").unwrap();
    c.execute("CREATE TABLE a__log(id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT)").unwrap();
    c.execute("CREATE TRIGGER a__tr AFTER INSERT ON a__t BEGIN INSERT INTO a__log(v) VALUES (NEW.v); END").unwrap();
    c.execute("PRAGMA application_id=1234; ").unwrap();
    c.execute("PRAGMA user_version=7").unwrap();
    c.execute("BEGIN IMMEDIATE").unwrap();
    for i in 0..20000 { let mut s=c.prepare("INSERT INTO a__t VALUES(?1,?2,?3)").unwrap();
        s.bind_at(1.try_into().unwrap(), Value::from_i64(i)).unwrap(); s.bind_at(2.try_into().unwrap(), Value::build_text(format!("row {i} {}", "x".repeat(100)))).unwrap(); s.bind_at(3.try_into().unwrap(), Value::from_i64(i*10)).unwrap(); s.run_ignore_rows().unwrap(); }
    c.execute("COMMIT").unwrap();
    ls(d.path());
    // open write txn on c while vacuum on c2
    c.execute("BEGIN IMMEDIATE").unwrap();
    c.execute("INSERT INTO a__t VALUES(-1,'uncommitted',0)").unwrap();
    let c2 = db.connect().unwrap();
    let snap = d.path().join("snap.db");
    let t=Instant::now();
    println!("vacuum {:?} {:?}", rows(&c2, &format!("VACUUM INTO '{}'", snap.display())), t.elapsed());
    c.execute("COMMIT").unwrap();
    println!("n main {:?}", rows(&c, "SELECT count(*) FROM a__t"));
    ls(d.path());
    { let s = open(&snap, OpenFlags::ReadOnly).unwrap(); let sc=s.connect().unwrap();
      let t=Instant::now();
      println!("integrity {:?} {:?}", rows(&sc,"PRAGMA integrity_check"), t.elapsed());
      println!("quick {:?}", rows(&sc,"PRAGMA quick_check"));
      println!("fk {:?}", rows(&sc,"PRAGMA foreign_key_check"));
      println!("n {:?} app {:?} ver {:?} log {:?} schema {:?}", rows(&sc,"SELECT count(*), min(id) FROM a__t"), rows(&sc,"PRAGMA application_id"), rows(&sc,"PRAGMA user_version"), rows(&sc,"SELECT count(*) FROM a__log"), rows(&sc,"SELECT name FROM sqlite_schema"));
      println!("write ro {:?}", sc.execute("INSERT INTO a__log(v) VALUES('x')"));
    }
    ls(d.path());
    // runaway
    c.set_query_timeout(Duration::from_millis(100));
    let t=Instant::now();
    println!("runaway {:?} {:?}", rows(&c, "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n) SELECT count(*) FROM n").map_err(|e|e.to_string()), t.elapsed());
    c.execute("BEGIN IMMEDIATE").unwrap();
    let t=Instant::now();
    println!("runaway insert {:?} {:?} autocommit {}", rows(&c, "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n) INSERT INTO a__log(v) SELECT i FROM n").map_err(|e|e.to_string()), t.elapsed(), c.get_auto_commit());
    c.set_query_timeout(Duration::ZERO);
    println!("rollback {:?}", c.execute("ROLLBACK"));
    println!("log {:?}", rows(&c,"SELECT count(*) FROM a__log"));
    println!("vac existing {:?}", rows(&c2, &format!("VACUUM INTO '{}'", snap.display())).map_err(|e|e.to_string()));
    println!("ckpt {:?}", rows(&c, "PRAGMA wal_checkpoint(TRUNCATE)"));
    let weak=Arc::downgrade(&db); drop(db); drop(c); drop(c2);
    println!("alive {}", weak.strong_count()); ls(d.path());
    // corrupt many
    let good = std::fs::read(&p).unwrap();
    let pages = good.len()/4096;
    let mut undetected=0; let mut kinds=std::collections::BTreeMap::new();
    for pg in (0..pages).step_by(7) { for (name,f) in [("zero",0u8),("ff",0xff),("rand",0x5a)] {
        let mut b=good.clone(); for x in &mut b[pg*4096..pg*4096+4096]{*x=f ^ if name=="rand" {*x} else {0};}
        let q=d.path().join(format!("c{pg}{name}.db")); std::fs::write(&q,&b).unwrap();
        let r = std::panic::catch_unwind(|| -> Result<String,String> { let s=open(&q,OpenFlags::ReadOnly).map_err(|e|format!("open {e}"))?; let c=s.connect().map_err(|e|format!("conn {e}"))?;
            c.set_query_timeout(Duration::from_secs(10));
            Ok(format!("{:?}", rows(&c,"PRAGMA integrity_check").map_err(|e|format!("ic {e}"))?)) });
        let k = match &r { Ok(Ok(s)) if s.contains("ok") && s.len()<60 => {undetected+=1; format!("OK! {name} {pg}")}, Ok(Ok(_))=>"reported".into(), Ok(Err(e))=>e.chars().take(60).collect(), Err(_)=>format!("PANIC {name}")};
        *kinds.entry(k).or_insert(0)+=1; std::fs::remove_file(&q).unwrap();
    }}
    println!("undetected {undetected} {kinds:#?}");
}
