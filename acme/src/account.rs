use jsonwebtoken::Algorithm;
use jsonwebtoken::EncodingKey;
use jsonwebtoken::Header;
use jsonwebtoken::jwk::Jwk;
use reqwest::Client;
use reqwest::header::CONTENT_TYPE;
use reqwest::header::LOCATION;
use serde::Deserialize;
use serde::Serialize;
use tracing::debug;

use crate::error::AcmeResult;

#[derive(Debug, Serialize, Default)]
pub struct NewAccountPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact: Option<Vec<String>>,

    #[serde(
        rename = "termsOfServiceAgreed",
        skip_serializing_if = "Option::is_none"
    )]
    pub terms_of_service_agreed: Option<bool>,

    #[serde(rename = "onlyReturnExisting", skip_serializing_if = "Option::is_none")]
    pub only_return_existing: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct Account {
    pub status: String,
    pub contact: Option<Vec<String>>,
    #[serde(
        rename = "termsOfServiceAgreed",
        skip_serializing_if = "Option::is_none"
    )]
    pub terms_of_service_agreed: Option<bool>,
    pub orders: Option<String>,
}

#[derive(Debug)]
pub struct NewAccountRes {
    pub account: Account,
    pub nonce: String,
    pub kid: String,
}

pub async fn new_account(
    client: &Client,
    url: &str,
    nonce: &str,
    payload: &NewAccountPayload,
    key: &EncodingKey,
    algorithm: Algorithm,
) -> AcmeResult<NewAccountRes> {
    let mut header = Header::new(algorithm);
    header.nonce = Some(nonce.to_owned());
    header.url = Some(url.to_owned());
    let jwk = Jwk::from_encoding_key(key, algorithm)?;
    header.jwk = Some(jwk);

    let e = crate::jws::create_jwk_jws(key, algorithm, Some(&payload), url, nonce)?;

    let b = serde_json::to_string(&e)?;
    let req = client
        .post(url)
        .body(b)
        .header(CONTENT_TYPE, "application/jose+json")
        .build()?;
    debug!("{:#?}", &req);
    let resp = client.execute(req).await?;
    debug!("{:#?}", &resp);
    debug!("{:#?}", &resp.headers());

    let nonce = resp
        .headers()
        .get("Replay-Nonce")
        .ok_or_else(|| crate::error::AcmeError::MissingHeader("Replay-Nonce".to_string()))?
        .to_str()?
        .to_owned();

    let kid = resp
        .headers()
        .get(LOCATION)
        .ok_or_else(|| crate::error::AcmeError::MissingHeader("Location".to_string()))?
        .to_str()?
        .to_owned();

    let text = resp.text().await?;
    debug!("{:#?}", &text);
    let account: Account = serde_json::from_str(&text)?;

    Ok(NewAccountRes {
        account,
        nonce,
        kid,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use jsonwebtoken::Algorithm;
    use jsonwebtoken::EncodingKey;
    use p256::elliptic_curve::Generate;
    use p256::pkcs8::EncodePrivateKey;
    use p256::pkcs8::LineEnding;
    use tempfile::tempdir;
    use tracing::debug;

    use crate::account::NewAccountPayload;
    use crate::error::AcmeResult;

    #[tokio::test]
    async fn it_works() -> AcmeResult<()> {
        // generate the key in memory: the test must not depend on files in the
        // working directory
        let secret = p256::SecretKey::generate();
        let pem = secret.to_pkcs8_pem(LineEnding::default())?;
        let key = EncodingKey::from_ec_pem(pem.as_bytes())?;

        let p = NewAccountPayload {
            contact: Some(vec!["mailto:<EMAIL>".to_string()]),
            terms_of_service_agreed: Some(true),
            ..Default::default()
        };

        let nonce = "test-nonce";
        let url = "https://example.com/new-account";
        let jws = crate::jws::create_jwk_jws(&key, Algorithm::ES256, Some(&p), url, nonce)?;
        debug!("{:#?}", &jws);

        Ok(())
    }

    #[test]
    fn jwk_gen_test() -> AcmeResult<()> {
        let key = p256::SecretKey::generate();
        let pk = key.public_key();

        let dir = tempdir()?;
        fs::write(dir.path().join("key.pem"), key.to_pkcs8_pem(LineEnding::default())?)?;
        fs::write(dir.path().join("pub.pem"), pk.to_string())?;
        assert!(dir.path().join("key.pem").is_file());
        assert!(dir.path().join("pub.pem").is_file());
        Ok(())
    }
}
