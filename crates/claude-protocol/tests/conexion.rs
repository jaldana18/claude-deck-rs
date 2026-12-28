//! La conexión contra un CLI simulado con tuberías en memoria.

use claude_protocol::{DecisionPermiso, Error, Mensaje, PeticionDelCli, conectar};
use futures_lite::io::BufReader;
use futures_lite::{AsyncBufReadExt, AsyncWriteExt, StreamExt};
use serde_json::{Value, json};

struct CliFalso {
    /// Lo que la conexión escribe en el stdin del CLI.
    entrada: futures_lite::io::Lines<BufReader<piper::Reader>>,
    /// El stdout del CLI.
    salida: piper::Writer,
}

impl CliFalso {
    async fn leer(&mut self) -> Value {
        serde_json::from_str(&self.entrada.next().await.unwrap().unwrap()).unwrap()
    }

    async fn escribir(&mut self, v: Value) {
        self.salida
            .write_all(format!("{v}\n").as_bytes())
            .await
            .unwrap();
    }
}

fn montar() -> (
    claude_protocol::Conexion,
    async_channel::Receiver<Mensaje>,
    CliFalso,
) {
    let (lee_stdout, escribe_stdout) = piper::pipe(64 * 1024);
    let (lee_stdin, escribe_stdin) = piper::pipe(64 * 1024);
    let (conexion, mensajes, lector) = conectar(lee_stdout, escribe_stdin);
    smol::spawn(lector).detach();
    let cli = CliFalso {
        entrada: BufReader::new(lee_stdin).lines(),
        salida: escribe_stdout,
    };
    (conexion, mensajes, cli)
}

#[test]
fn una_peticion_de_control_recibe_su_respuesta() {
    smol::block_on(async {
        let (conexion, _mensajes, mut cli) = montar();
        let c = conexion.clone();
        let peticion = smol::spawn(async move { c.inicializar().await });

        let enviada = cli.leer().await;
        assert_eq!(enviada["type"], "control_request");
        assert_eq!(enviada["request"]["subtype"], "initialize");
        let id = enviada["request_id"].as_str().unwrap().to_owned();

        // Una respuesta con otro id no debe resolver la nuestra.
        cli.escribir(json!({"type":"control_response","response":{"subtype":"success","request_id":"ajeno","response":{}}})).await;
        cli.escribir(json!({"type":"control_response","response":{"subtype":"success","request_id":id,"response":{"models":[1]}}})).await;
        assert_eq!(peticion.await.unwrap(), json!({"models":[1]}));
    });
}

#[test]
fn un_error_de_control_llega_como_error() {
    smol::block_on(async {
        let (conexion, _m, mut cli) = montar();
        let c = conexion.clone();
        let peticion = smol::spawn(async move { c.interrumpir().await });
        let id = cli.leer().await["request_id"].as_str().unwrap().to_owned();
        cli.escribir(json!({"type":"control_response","response":{"subtype":"error","request_id":id,"error":"nada que interrumpir"}})).await;
        assert!(matches!(peticion.await, Err(Error::Control(e)) if e == "nada que interrumpir"));
    });
}

#[test]
fn permiso_llega_como_mensaje_y_se_responde() {
    smol::block_on(async {
        let (conexion, mensajes, mut cli) = montar();
        cli.escribir(json!({"type":"control_request","request_id":"p1","request":{
            "subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"tool_use_id":"toolu_1"}}))
            .await;
        let Mensaje::PeticionControl(p) = mensajes.recv().await.unwrap() else {
            panic!("se esperaba la petición de permiso")
        };
        let PeticionDelCli::UsarHerramienta(permiso) = &p.peticion else {
            panic!()
        };
        conexion
            .responder_permiso(&p.request_id, permiso, &DecisionPermiso::permitir())
            .await
            .unwrap();
        assert_eq!(
            cli.leer().await,
            json!({"type":"control_response","response":{"subtype":"success","request_id":"p1",
                "response":{"behavior":"allow","updatedInput":{"command":"ls"},"toolUseID":"toolu_1"}}})
        );
    });
}

#[test]
fn una_peticion_del_cli_no_soportada_se_rechaza_sola() {
    smol::block_on(async {
        let (_conexion, mensajes, mut cli) = montar();
        cli.escribir(json!({"type":"control_request","request_id":"h1","request":{"subtype":"hook_callback"}}))
            .await;
        let respuesta = cli.leer().await;
        assert_eq!(respuesta["response"]["subtype"], "error");
        assert_eq!(respuesta["response"]["request_id"], "h1");
        // No se reenvía a la app.
        assert!(mensajes.try_recv().is_err());
    });
}

#[test]
fn si_el_cli_se_cierra_las_peticiones_pendientes_fallan() {
    smol::block_on(async {
        let (conexion, mensajes, mut cli) = montar();
        let c = conexion.clone();
        let peticion = smol::spawn(async move { c.uso_contexto().await });
        cli.leer().await;
        drop(cli);
        assert!(matches!(peticion.await, Err(Error::Cerrada)));
        assert!(mensajes.recv().await.is_err(), "el canal se cierra");
        assert!(matches!(conexion.interrumpir().await, Err(Error::Cerrada)));
    });
}

#[test]
fn una_linea_que_no_es_json_no_corta_la_lectura() {
    smol::block_on(async {
        let (_c, mensajes, mut cli) = montar();
        cli.salida.write_all(b"esto no es json\n").await.unwrap();
        cli.escribir(json!({"type":"result","subtype":"success"}))
            .await;
        assert!(matches!(mensajes.recv().await.unwrap(), Mensaje::Otro(_)));
        assert!(matches!(mensajes.recv().await.unwrap(), Mensaje::Resultado(r) if r.es_exito()));
    });
}
