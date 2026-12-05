from http import HTTPStatus
from typing import Any
from urllib.parse import quote

import httpx2

from ... import errors
from ...client import AuthenticatedClient, Client
from ...types import Response


def _get_kwargs(
    ip: str,
) -> dict[str, Any]:

    _kwargs: dict[str, Any] = {
        "method": "put",
        "url": f"/blocked-ips/{quote(str(ip), safe='')}",
    }

    return _kwargs


def _parse_response(*, client: AuthenticatedClient | Client, response: httpx2.Response) -> Any | None:
    if response.status_code == 204:
        return None

    if response.status_code == 401:
        return None

    if response.status_code == 403:
        return None

    if response.status_code == 404:
        return None

    if response.status_code == 503:
        return None

    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(*, client: AuthenticatedClient | Client, response: httpx2.Response) -> Response[Any]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    ip: str,
    *,
    client: AuthenticatedClient,
) -> Response[Any]:
    """Block an address: refuse it on every hub of the backplane.

     Every open socket from that address is closed within a heartbeat, whichever agent it carries, and
    every later
    connection from it is refused. The block outlives a hub restart: a local hub saves it with its
    registry, and a
    NATS-backed hub keeps it in the shared blocklist.

    Blocking an address already blocked succeeds again, so the request can be repeated safely. A path
    segment that
    is not an IPv4 or IPv6 address matches no route and is answered 404.

    Args:
        ip (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx2.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Any]
    """

    kwargs = _get_kwargs(
        ip=ip,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


async def asyncio_detailed(
    ip: str,
    *,
    client: AuthenticatedClient,
) -> Response[Any]:
    """Block an address: refuse it on every hub of the backplane.

     Every open socket from that address is closed within a heartbeat, whichever agent it carries, and
    every later
    connection from it is refused. The block outlives a hub restart: a local hub saves it with its
    registry, and a
    NATS-backed hub keeps it in the shared blocklist.

    Blocking an address already blocked succeeds again, so the request can be repeated safely. A path
    segment that
    is not an IPv4 or IPv6 address matches no route and is answered 404.

    Args:
        ip (str):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx2.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Any]
    """

    kwargs = _get_kwargs(
        ip=ip,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)
